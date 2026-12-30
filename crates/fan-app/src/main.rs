#![cfg_attr(not(test), windows_subsystem = "windows")]

mod cli;
mod detector;
mod flyout;
mod ipc;
mod service;
mod theme;
mod tray;
mod ui;
mod updater;

fn attach_parent_console() {
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn ensure_tray_running() {
    use std::os::windows::process::CommandExt;
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let exists = unsafe {
        FindWindowW(w!("AerisFanTrayWindow"), None)
            .map(|h| !h.0.is_null())
            .unwrap_or(false)
    };
    if !exists {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe)
                .arg("--tray")
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let res = match args.first().map(|s| s.as_str()) {
        Some("--service") => service::run_as_service(),
        Some("--tray") => tray::run_tray(),
        Some("--flyout") => flyout::run_flyout(),
        Some("--ui") => ui::run_ui(),
        None => {
            ensure_tray_running();
            flyout::run_flyout()
        }
        Some("--run-console") => {
            attach_parent_console();
            service::run_console()
        }
        Some("install") => {
            attach_parent_console();
            service::install_service()
        }
        Some("uninstall") => {
            attach_parent_console();
            service::uninstall_service()
        }
        Some(cmd) => {
            attach_parent_console();
            cli::run_cli(cmd, &args[1..])
        }
    };

    if let Err(e) = res {
        eprintln!("aeris-fan error: {e}");
        std::process::exit(1);
    }
}
