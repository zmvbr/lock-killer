use crate::file_users::users_of;
use crate::handles::{loaded_files, open_items};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// Ending any of these takes down Windows or the user's session.
const PROTECTED: &[&str] = &[
    "system", "registry", "smss", "csrss", "wininit", "winlogon", "services", "lsass", "lsaiso",
    "svchost", "spoolsv", "dwm", "explorer", "fontdrvhost", "memory compression",
];

/// Shipped in the Windows folder, but commonly started by the user.
const USER_TOOLS_IN_WINDOWS: &[&str] =
    &["powershell", "powershell_ise", "cmd", "conhost", "notepad", "mspaint", "wsl", "py", "pyw"];

const MAX_FILES_SHOWN: usize = 50;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Holder {
    pid: u32,
    name: String,
    /// Unix seconds, 0 when unknown. Identifies the process together with the PID.
    started_at: u64,
    protected: bool,
    exe: Option<PathBuf>,
    command: Option<String>,
    /// Paths in use, relative to the target when it is a folder. Folders end in a backslash.
    files: Vec<String>,
    /// There are more files in use than `files` lists.
    more_files: bool,
    /// The process runs with the target, or a folder in it, as its current folder.
    current_folder: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    path: String,
    is_folder: bool,
    /// Processes that need administrator rights to check.
    unchecked: usize,
    holders: Vec<Holder>,
}

struct Proc {
    pid: u32,
    parent: Option<u32>,
    name: String,
    exe: Option<PathBuf>,
    cwd: Option<PathBuf>,
    command: Option<String>,
    started_at: u64,
}

fn processes() -> Result<HashMap<u32, Proc>, String> {
    let mut system = System::new().map_err(|e| format!("Could not read processes: {e}"))?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always)
            .with_cwd(UpdateKind::Always)
            .without_tasks(),
    );
    Ok(system
        .processes()
        .values()
        .map(|p| {
            let command: Vec<_> = p.cmd().iter().map(|s| s.to_string_lossy()).collect();
            let proc = Proc {
                pid: p.pid().as_u32(),
                parent: p.parent().map(|p| p.as_u32()),
                name: p.name().to_string_lossy().into_owned(),
                exe: p.exe().map(Path::to_path_buf),
                cwd: p.cwd().map(Path::to_path_buf),
                command: (!command.is_empty()).then(|| command.join(" ")),
                started_at: p.start_time(),
            };
            (proc.pid, proc)
        })
        .collect())
}

fn is_protected(proc: &Proc) -> bool {
    let name = proc.name.to_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    if proc.pid <= 4 || proc.pid == std::process::id() || PROTECTED.contains(&name) {
        return true;
    }
    let in_windows = proc.exe.as_ref().is_some_and(|exe| {
        let exe = exe.to_string_lossy().to_lowercase();
        exe.get(1..).is_some_and(|rest| rest.starts_with(":\\windows\\"))
    });
    in_windows && !USER_TOOLS_IN_WINDOWS.contains(&name)
}

/// This app and the WebView2 processes it started.
fn own_processes(procs: &HashMap<u32, Proc>) -> HashSet<u32> {
    let mut own = HashSet::from([std::process::id()]);
    loop {
        let before = own.len();
        for proc in procs.values() {
            let parent = proc.parent.filter(|p| own.contains(p)).and_then(|p| procs.get(&p));
            // A child older than its parent means Windows reused the parent's PID.
            if parent.is_some_and(|p| proc.started_at >= p.started_at) {
                own.insert(proc.pid);
            }
        }
        if own.len() == before {
            return own;
        }
    }
}

/// Explorer's "Copy as path" adds quotes.
pub fn clean_path(input: &str) -> Result<PathBuf, String> {
    let text = input.trim().trim_matches('"').trim();
    if text.is_empty() {
        return Err("Enter the path of a file or folder.".into());
    }
    let path = Path::new(text);
    if !path.is_absolute() {
        return Err("Enter the full path, starting with the drive letter.".into());
    }
    // Rebuilding from components drops a trailing separator and normalizes slashes.
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    Ok(path.components().collect())
}

/// Windows paths ignore case, and some come with a `\\\\?\\` prefix.
fn key(path: &Path) -> PathBuf {
    let text = path.to_string_lossy().to_lowercase();
    let plain = match text.strip_prefix(r"\\?\") {
        Some(rest) => match rest.strip_prefix(r"unc\") {
            Some(share) => format!(r"\\{share}"),
            None => rest.to_string(),
        },
        None => text,
    };
    plain.into()
}

/// The part of `path` below `folder`, or `None` when it is somewhere else.
fn below(path: &Path, folder: &Path) -> Option<String> {
    let depth = key(path).strip_prefix(key(folder)).ok()?.components().count();
    let parts: Vec<_> = path.components().map(|c| c.as_os_str().to_string_lossy()).collect();
    Some(parts[parts.len() - depth..].join(r"\"))
}

#[derive(Default)]
struct Usage {
    files: Vec<String>,
    more: bool,
}

impl Usage {
    fn add(&mut self, file: String) {
        if self.files.contains(&file) {
            return;
        }
        if self.files.len() < MAX_FILES_SHOWN {
            self.files.push(file);
        } else {
            self.more = true;
        }
    }
}

type Users = BTreeMap<u32, Usage>;

fn users_of_file(path: &Path) -> Result<Users, String> {
    let pids = users_of(path).ok_or("Windows did not let Lock Killer check this file.")?;
    let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
    let mut users = Users::new();
    for pid in pids {
        users.entry(pid).or_default().add(name.clone());
    }
    Ok(users)
}

/// Also returns how many processes could not be read.
fn users_of_folder(path: &Path, procs: &HashMap<u32, &Proc>) -> Result<(Users, usize), String> {
    // Handles report the real location, so a junction or mapped drive has to be resolved.
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let pids: HashSet<u32> = procs.keys().copied().collect();
    let mut users = Users::new();

    let open = open_items(&pids)?;
    for item in open.items {
        let Some(mut name) = below(&item.path, &real) else { continue };
        if item.path.is_dir() {
            // Explorer and other parts of Windows watch folders without locking them. The
            // current folder of a process is reported on its own.
            let proc = procs[&item.pid];
            let is_current = proc.cwd.as_ref().is_some_and(|cwd| key(cwd) == key(&item.path));
            if is_current || is_protected(proc) {
                continue;
            }
            name.push('\\');
        }
        users.entry(item.pid).or_default().add(name);
    }
    for (pid, files) in loaded_files(&pids) {
        for name in files.iter().filter_map(|f| below(f, path).or_else(|| below(f, &real))) {
            users.entry(pid).or_default().add(name);
        }
    }
    for proc in procs.values() {
        if proc.cwd.as_ref().is_some_and(|cwd| below(cwd, path).is_some()) {
            users.entry(proc.pid).or_default();
        }
    }
    let unchecked = open.denied.iter().filter(|pid| !is_protected(procs[pid])).count();
    Ok((users, unchecked))
}

pub fn scan(input: &str) -> Result<Report, String> {
    scan_except(input, own_processes)
}

fn scan_except(
    input: &str,
    hidden: impl Fn(&HashMap<u32, Proc>) -> HashSet<u32>,
) -> Result<Report, String> {
    let path = clean_path(input)?;
    let meta = std::fs::metadata(&path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "Nothing exists at this path.".to_string(),
        std::io::ErrorKind::PermissionDenied => "Windows denied access to this path.".to_string(),
        _ => format!("Could not read this path: {e}"),
    })?;
    let is_folder = meta.is_dir();

    let all = processes()?;
    let hidden = hidden(&all);
    let procs: HashMap<u32, &Proc> =
        all.iter().filter(|(pid, _)| !hidden.contains(pid)).map(|(pid, p)| (*pid, p)).collect();
    let (users, unchecked) =
        if is_folder { users_of_folder(&path, &procs)? } else { (users_of_file(&path)?, 0) };

    let mut holders: Vec<Holder> = users
        .into_iter()
        .filter_map(|(pid, usage)| procs.get(&pid).map(|proc| (proc, usage)))
        .map(|(proc, usage)| Holder {
            pid: proc.pid,
            name: proc.name.clone(),
            started_at: proc.started_at,
            protected: is_protected(proc),
            exe: proc.exe.clone(),
            command: proc.command.clone(),
            files: usage.files,
            more_files: usage.more,
            current_folder: proc
                .cwd
                .as_ref()
                .filter(|cwd| is_folder && below(cwd, &path).is_some())
                .map(|cwd| cwd.components().collect::<PathBuf>().to_string_lossy().into_owned()),
        })
        .collect();
    holders.sort_by_key(|h| (h.protected, h.name.to_lowercase(), h.pid));

    Ok(Report { path: path.to_string_lossy().into_owned(), is_folder, unchecked, holders })
}

/// Reads the process again, so a reused PID or a protected process is never stopped.
pub fn kill(pid: u32, started_at: u64) -> Result<(), String> {
    let procs = processes()?;
    let Some(proc) = procs.get(&pid) else {
        return Ok(());
    };
    if proc.started_at != started_at {
        return Err("This process has exited and another one has its PID. Check the list again.".into());
    }
    if is_protected(proc) {
        return Err("Windows needs this process, so Lock Killer will not stop it.".into());
    }
    terminate(pid)
}

/// Ends the process and waits until Windows has closed its files.
fn terminate(pid: u32) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    };

    // SAFETY: the handle is checked before use and closed exactly once.
    let (error, exited) = unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            (GetLastError(), false)
        } else {
            let ok = TerminateProcess(handle, 1);
            let error = if ok == 0 { GetLastError() } else { 0 };
            let exited = WaitForSingleObject(handle, if ok == 0 { 0 } else { 3000 }) == WAIT_OBJECT_0;
            CloseHandle(handle);
            (error, exited)
        }
    };
    match error {
        _ if exited => Ok(()),
        // Invalid parameter: the process had already exited.
        ERROR_INVALID_PARAMETER => Ok(()),
        0 => Err("The process did not exit in 3 seconds.".into()),
        ERROR_ACCESS_DENIED => {
            Err("Access denied. Run Lock Killer as administrator to stop this process.".into())
        }
        code => Err(format!("Windows could not stop the process (error {code}).")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lock-killer-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        dir
    }

    /// The processes these tests start are children of this one, so do not hide children.
    fn scan_all(path: &Path) -> Report {
        scan_except(path.to_str().unwrap(), |_| HashSet::from([std::process::id()])).unwrap()
    }

    /// PowerShell that runs `script` and then waits.
    fn spawn(script: &str, cwd: &Path) -> Child {
        Command::new("powershell")
            .args(["-NoProfile", "-Command", &format!("{script}; Start-Sleep 60")])
            .current_dir(cwd)
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    }

    fn wait_for(path: &Path, pid: u32, ready: impl Fn(&Holder) -> bool) -> Holder {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let report = scan_all(path);
            if let Some(h) = report.holders.into_iter().find(|h| h.pid == pid && ready(h)) {
                return h;
            }
            assert!(Instant::now() < deadline, "process was not found");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    fn finds_the_locked_file_and_frees_it() {
        let dir = temp("file");
        for i in 0..40 {
            File::create(dir.join(format!("{i}.txt"))).unwrap();
        }
        let target = dir.join("sub").join("locked.txt");
        File::create(&target).unwrap();
        let script = format!("$f=[IO.File]::Open('{}','Open','Read','None')", target.display());
        let mut child = spawn(&script, &std::env::temp_dir());

        let holder = wait_for(&dir, child.id(), |h| !h.files.is_empty());
        assert_eq!(holder.files, [r"sub\locked.txt"]);
        assert!(holder.current_folder.is_none() && !holder.protected);
        let powershell = holder.exe.unwrap();
        let system = scan_all(powershell.parent().unwrap());
        assert!(system.holders.iter().any(|h| h.pid == holder.pid), "running programs are found");
        wait_for(&target, child.id(), |h| !h.files.is_empty());
        assert!(fs::remove_file(&target).is_err());

        assert!(kill(holder.pid, holder.started_at + 1).is_err());
        kill(holder.pid, holder.started_at).unwrap();
        child.wait().unwrap();
        fs::remove_file(&target).unwrap();
        assert!(scan_all(&dir).holders.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn finds_a_process_running_in_the_folder() {
        let dir = temp("cwd");
        let mut child = spawn("", &dir.join("sub"));
        let holder = wait_for(&dir, child.id(), |h| h.current_folder.is_some());
        assert!(holder.files.is_empty(), "the current folder is not listed twice");
        assert_eq!(holder.current_folder.unwrap(), dir.join("sub").to_string_lossy());
        assert!(scan(dir.to_str().unwrap()).unwrap().holders.is_empty(), "own processes are hidden");
        kill(holder.pid, holder.started_at).unwrap();
        child.wait().unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    /// Run with: cargo test --release -- --ignored --nocapture
    #[test]
    #[ignore = "measures speed on the folder in LOCK_KILLER_BENCH"]
    fn speed() {
        let path = std::env::var("LOCK_KILLER_BENCH").unwrap();
        let start = Instant::now();
        let report = scan(&path).unwrap();
        println!("{} unchecked processes, {:?}", report.unchecked, start.elapsed());
        for h in report.holders {
            println!("  {} {} files, more: {}, protected: {}", h.name, h.files.len(), h.more_files, h.protected);
        }
    }

    #[test]
    fn cleans_paths() {
        assert_eq!(clean_path("  \"C:\\a b\\c.txt\" ").unwrap(), Path::new(r"C:\a b\c.txt"));
        assert_eq!(clean_path("C:/a/b/").unwrap().to_str(), Some(r"C:\a\b"));
        assert_eq!(clean_path(r"C:\").unwrap().to_str(), Some(r"C:\"));
        assert!(clean_path("a.txt").is_err() && clean_path(" ").is_err());
    }

    #[test]
    fn compares_whole_folder_names() {
        let name = |path: &str, folder: &str| below(Path::new(path), Path::new(folder));
        assert_eq!(name(r"\\?\c:\CODE\app\Src\A.ts", r"C:\code\App").unwrap(), r"Src\A.ts");
        assert_eq!(name(r"C:\code\app\", r"C:\code\app").unwrap(), "");
        assert_eq!(name(r"\\?\UNC\nas\share\a\b", r"\\nas\share\a").unwrap(), "b");
        assert_eq!(name(r"C:\a\b.txt", r"C:\").unwrap(), r"a\b.txt");
        assert!(name(r"C:\code\app2", r"C:\code\app").is_none());
    }

    #[test]
    fn protects_windows_processes() {
        let proc = |name: &str, exe: &str| Proc {
            pid: 5000,
            parent: None,
            name: name.into(),
            exe: Some(exe.into()),
            cwd: None,
            command: None,
            started_at: 1,
        };
        assert!(is_protected(&proc("explorer.exe", r"C:\Windows\explorer.exe")));
        assert!(is_protected(&proc("SearchHost.exe", r"C:\Windows\SystemApps\SearchHost.exe")));
        assert!(!is_protected(&proc("powershell.exe", r"C:\Windows\System32\powershell.exe")));
        assert!(!is_protected(&proc("node.exe", r"C:\Program Files\nodejs\node.exe")));
    }
}
