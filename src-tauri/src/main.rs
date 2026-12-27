#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod file_users;
mod handles;
mod icon;
mod locks;
mod motion;

use locks::Report;
use std::thread;
use std::time::Duration;
use tauri::{Manager, WindowEvent};

#[tauri::command(async)]
fn scan(path: String) -> Result<Report, String> {
    locks::scan(&path)
}

#[tauri::command(async)]
fn kill(pid: u32, started_at: u64) -> Result<(), String> {
    locks::kill(pid, started_at)
}

/// Raw pixels for a canvas. Empty when the program has no icon.
#[tauri::command(async)]
fn icon(exe: String) -> tauri::ipc::Response {
    tauri::ipc::Response::new(icon::of_program(exe.as_ref()).unwrap_or_default())
}

/// The path from the command line, which is how "Send to" and "Open with" pass one.
#[tauri::command]
fn initial_path() -> Option<String> {
    let path = std::path::absolute(std::env::args_os().nth(1)?).ok()?;
    Some(path.to_string_lossy().into_owned())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let window = app.get_webview_window("main").expect("main window is configured");
            motion::enable(window.hwnd()?.0);
            // The page shows the window once it has content. Never leave it hidden if that fails.
            thread::spawn(move || {
                thread::sleep(Duration::from_secs(3));
                if !window.is_visible().unwrap_or(false) {
                    let _ = window.show();
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                // Hide first, so Windows animates the full window and not a blank one.
                api.prevent_close();
                let _ = window.hide();
                let app = window.app_handle().clone();
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(250));
                    app.exit(0);
                });
            }
        })
        .invoke_handler(tauri::generate_handler![scan, kill, icon, initial_path])
        .run(tauri::generate_context!())
        .expect("error while running Lock Killer");
}
