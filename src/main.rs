#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod instance;
#[cfg(target_os = "linux")]
#[path = "instance_linux.rs"]
mod instance;
#[cfg(target_os = "linux")]
mod linux;
mod storage;
#[cfg(windows)]
mod win;

fn main() {
    #[cfg(windows)]
    win::run();
    #[cfg(target_os = "linux")]
    linux::run();
    #[cfg(not(any(windows, target_os = "linux")))]
    eprintln!("SimpleNotes requires Windows 10 or later, or Linux.");
}
