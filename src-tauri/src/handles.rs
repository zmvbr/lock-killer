//! Lists what every process has open, without touching the files themselves.
//!
//! Asking Windows about one file at a time takes milliseconds each, so a large folder would
//! take a minute. Reading all open handles once takes the same short time for any folder.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows_sys::Wdk::Storage::FileSystem::{FileFsDeviceInformation, NtQueryVolumeInformationFile};
use windows_sys::Wdk::System::SystemInformation::NtQuerySystemInformation;
use windows_sys::Win32::Foundation::{
    CloseHandle, DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE, INVALID_HANDLE_VALUE,
    STATUS_INFO_LENGTH_MISMATCH,
};
use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, MODULEENTRY32W, TH32CS_SNAPMODULE,
    TH32CS_SNAPMODULE32,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

const SYSTEM_EXTENDED_HANDLE_INFORMATION: i32 = 64;
/// Disk, disk file system and network file system.
const DISK_DEVICES: [u32; 3] = [0x07, 0x08, 0x14];
/// A handle that takes longer than this is stuck behind a read that may never end.
const STUCK: Duration = Duration::from_millis(400);

/// Handles that got stuck once, as (PID, handle). Later scans skip them.
static STUCK_HANDLES: Mutex<Option<HashSet<(u32, usize)>>> = Mutex::new(None);

pub struct OpenItem {
    pub pid: u32,
    /// In the `\\?\` form.
    pub path: PathBuf,
}

#[derive(Default)]
pub struct OpenItems {
    pub items: Vec<OpenItem>,
    /// Processes that need more rights to read.
    pub denied: HashSet<u32>,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct HandleEntry {
    object: usize,
    pid: usize,
    handle: usize,
    access: u32,
    trace: u16,
    kind: u16,
    attributes: u32,
    reserved: u32,
}

struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by this value and closed once.
        unsafe { CloseHandle(self.0) };
    }
}

enum Message {
    Starting(usize),
    Found(OpenItem),
    Denied(u32),
}

/// Every open file and folder of the processes in `pids`.
pub fn open_items(pids: &HashSet<u32>) -> Result<OpenItems, String> {
    let mut stuck = STUCK_HANDLES.lock().unwrap_or_else(|e| e.into_inner());
    let stuck = stuck.get_or_insert_default();
    let entries: Vec<(u32, usize)> = file_handles()?
        .into_iter()
        .filter(|entry| pids.contains(&entry.0) && !stuck.contains(entry))
        .collect();
    let entries = Arc::new(entries);

    let mut found = OpenItems::default();
    let mut next = 0;
    // Each round is one worker. A stuck worker is left behind and a new one skips its handle.
    while next < entries.len() {
        let (sender, receiver) = channel();
        let work = Arc::clone(&entries);
        let first = next;
        std::thread::spawn(move || read_handles(&work, first, &sender));
        loop {
            match receiver.recv_timeout(STUCK) {
                Ok(Message::Starting(index)) => next = index,
                Ok(Message::Found(item)) => found.items.push(item),
                Ok(Message::Denied(pid)) => {
                    found.denied.insert(pid);
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(found),
                Err(RecvTimeoutError::Timeout) => {
                    stuck.insert(entries[next]);
                    next += 1;
                    break;
                }
            }
        }
    }
    Ok(found)
}

/// Stops when the receiver is gone, which is when this worker was given up as stuck.
fn read_handles(entries: &[(u32, usize)], first: usize, sender: &Sender<Message>) {
    let mut current: Option<(u32, Option<Owned>)> = None;
    for (index, &(pid, handle)) in entries.iter().enumerate().skip(first) {
        if sender.send(Message::Starting(index)).is_err() {
            return;
        }
        if current.as_ref().is_none_or(|(owner, _)| *owner != pid) {
            // SAFETY: the result is checked before use.
            let process = unsafe { OpenProcess(PROCESS_DUP_HANDLE, 0, pid) };
            if process.is_null() {
                let _ = sender.send(Message::Denied(pid));
            }
            current = Some((pid, (!process.is_null()).then(|| Owned(process))));
        }
        let Some((_, Some(process))) = &current else { continue };
        if let Some(path) = describe(process, handle) {
            let _ = sender.send(Message::Found(OpenItem { pid, path }));
        }
    }
}

fn describe(process: &Owned, handle: usize) -> Option<PathBuf> {
    // SAFETY: the copy is checked, owned and closed once. All buffers have the lengths passed.
    unsafe {
        let mut copy = null_mut();
        let me = GetCurrentProcess();
        if DuplicateHandle(process.0, handle as HANDLE, me, &mut copy, 0, 0, DUPLICATE_SAME_ACCESS) == 0 {
            return None;
        }
        let copy = Owned(copy);

        // Pipes can block every other question until they receive data. This one does not wait.
        let mut device = [0u32; 2];
        let mut io: IO_STATUS_BLOCK = std::mem::zeroed();
        let status = NtQueryVolumeInformationFile(
            copy.0,
            &mut io,
            device.as_mut_ptr().cast(),
            size_of_val(&device) as u32,
            FileFsDeviceInformation,
        );
        if status < 0 || !DISK_DEVICES.contains(&device[0]) {
            return None;
        }

        let mut name = vec![0u16; 512];
        let mut length = GetFinalPathNameByHandleW(copy.0, name.as_mut_ptr(), name.len() as u32, 0);
        if length as usize >= name.len() {
            name.resize(length as usize + 1, 0);
            length = GetFinalPathNameByHandleW(copy.0, name.as_mut_ptr(), name.len() as u32, 0);
        }
        if length == 0 || length as usize >= name.len() {
            return None;
        }
        Some(OsString::from_wide(&name[..length as usize]).into())
    }
}

/// (PID, handle) of every file handle on the system, grouped by process.
fn file_handles() -> Result<Vec<(u32, usize)>, String> {
    // The number for "file" changes between Windows versions, so find it with a known file.
    let known = std::env::current_exe()
        .and_then(std::fs::File::open)
        .map_err(|e| format!("Could not read open files: {e}"))?;
    let known_handle = std::os::windows::io::AsRawHandle::as_raw_handle(&known) as usize;

    let mut buffer: Vec<usize> = vec![0; 1 << 19];
    loop {
        let bytes = size_of_val(buffer.as_slice()) as u32;
        // SAFETY: `buffer` has the length that is passed.
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_EXTENDED_HANDLE_INFORMATION,
                buffer.as_mut_ptr().cast(),
                bytes,
                null_mut(),
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH && buffer.len() < 1 << 27 {
            buffer.resize(buffer.len() * 2, 0);
            continue;
        }
        if status < 0 {
            return Err(format!("Windows could not list open files (error {status:#x})."));
        }
        break;
    }
    // Two numbers come first: the count and a reserved one.
    let room = (buffer.len() - 2) * size_of::<usize>() / size_of::<HandleEntry>();
    let count = buffer[0].min(room);
    // SAFETY: Windows wrote `count` entries, which fit in `buffer` and have its alignment.
    let entries = unsafe { std::slice::from_raw_parts(buffer[2..].as_ptr().cast::<HandleEntry>(), count) };

    let me = std::process::id() as usize;
    let kind = entries
        .iter()
        .find(|e| e.pid == me && e.handle == known_handle)
        .map(|e| e.kind)
        .ok_or("Windows did not list this app's own files.")?;
    let mut found: Vec<_> =
        entries.iter().filter(|e| e.kind == kind).map(|e| (e.pid as u32, e.handle)).collect();
    found.sort_unstable();
    Ok(found)
}

/// Programs and libraries that each process has loaded. They are locked without a handle.
pub fn loaded_files(pids: &HashSet<u32>) -> HashMap<u32, Vec<PathBuf>> {
    let mut found = HashMap::new();
    for &pid in pids {
        // SAFETY: the snapshot is checked, owned and closed once. `dwSize` is set as documented.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid);
            if snapshot == INVALID_HANDLE_VALUE {
                continue;
            }
            let snapshot = Owned(snapshot);
            let mut module: MODULEENTRY32W = std::mem::zeroed();
            module.dwSize = size_of::<MODULEENTRY32W>() as u32;
            let mut paths = Vec::new();
            let mut more = Module32FirstW(snapshot.0, &mut module) != 0;
            while more {
                let end = module.szExePath.iter().position(|c| *c == 0).unwrap_or(0);
                paths.push(OsString::from_wide(&module.szExePath[..end]).into());
                more = Module32NextW(snapshot.0, &mut module) != 0;
            }
            found.insert(pid, paths);
        }
    }
    found
}
