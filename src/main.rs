//! FOUR — Ultra-light smart keyboard launcher for Windows 11.
//!
//! Release builds use the Windows GUI subsystem so no console window flashes;
//! debug builds (`cargo run`) keep the console attached for easy diagnostics.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod core;
mod indexing;
mod input;
mod logger;
mod plugins;
mod providers;
mod updater;
mod win32;

fn main() {
    logger::install_panic_hook();
    let log_path = logger::init();
    updater::cleanup_old_exe();

    let version = env!("CARGO_PKG_VERSION");
    logger::info(&format!("FOUR v{version} starting"));

    let (initial_config, initial_error) = config::load_or_create();
    let hotkey = initial_config.general.hotkey.clone();

    println!("FOUR v{version} running in background (system tray).");
    println!("Press {hotkey} to show/hide, type /help for commands, or right-click tray -> Quit.");
    println!("Config: {}", config::config_file_path().display());
    println!("Log:    {}", log_path.display());

    if let Err(err) = win32::window::run(initial_config, initial_error) {
        logger::error(&format!("Fatal startup error: {err}"));
        eprintln!("FOUR failed to start: {err}");
        std::process::exit(1);
    }
}
