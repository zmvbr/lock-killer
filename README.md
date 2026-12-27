<div align="center">
  <img src="app-icon.svg" width="96" alt="" />
  <h1>Lock Killer</h1>
  <p>See what is using a file or folder, and stop it.</p>
</div>

![Lock Killer showing three processes that use a project folder](docs/screenshot.png)

"The action can't be completed because the file is open in another program." Windows often does not say which one. Drop the file or folder on Lock Killer and it shows you.

It is a small Windows desktop app built with [Tauri](https://tauri.app), Rust and TypeScript.

## Features

- **Files and folders.** Drop one, paste its path, or pick it.
- **The exact reason** for each process: the files it has open, or that it runs inside the folder.
- **Kill one or all**, after you confirm.
- **Live.** The list updates by itself, and the padlock opens when nothing is left.
- **Fast on large folders.** It reads the list of open files once and does not search the folder.
- **Protects Windows.** System processes are listed but can't be stopped from the app.

## Install

There is no signed release yet, so [build it from source](#build-from-source). The build creates an installer. Because it is unsigned, Windows SmartScreen may show a warning when you run it.

## Use

1. Drop a file or folder on the window.
2. Press **Kill** to see the details of a process, then confirm.
3. When the window turns green, nothing that Lock Killer can see uses it.

A kill ends the process immediately, so unsaved work in it is lost.

| Key | Action |
| --- | --- |
| `/` | Go to the path field |
| `Enter` | Check the path |
| `Esc` | Close the details, or clear the path |

You can also start it with a path:

```powershell
& "lock-killer.exe" "C:\code\storefront"
```

## Build from source

You need:

- [Node.js](https://nodejs.org) 22.12 or later
- [Rust](https://rustup.rs)
- [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with **Desktop development with C++**

```powershell
npm install
npm run tauri build
```

The results are in `src-tauri/target/release`:

- App: `lock-killer.exe`
- Installer: `bundle/nsis/Lock Killer_0.1.0_x64-setup.exe`

## Develop

```powershell
npm run tauri dev
```

Run the Rust tests:

```powershell
cargo test --manifest-path src-tauri/Cargo.toml
```

| Path | Contents |
| --- | --- |
| `src/main.ts` | Interface logic |
| `src/motion.ts` | Springs and every animation |
| `src-tauri/src/locks.rs` | Combines the sources below, and stops processes |
| `src-tauri/src/handles.rs` | Open files and loaded libraries of all processes, for folders |
| `src-tauri/src/file_users.rs` | Processes that use one file |

## Limits

- Windows only. It is built and tested on Windows 11.
- For a folder, processes that run as administrator are only visible if Lock Killer does too. It tells you how many it could not check.
- Explorer and other parts of Windows that only watch a folder are not listed.
