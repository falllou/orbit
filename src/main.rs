#![cfg_attr(windows, windows_subsystem = "windows")]
// Elsewhere, only the tests of the parts that need no Windows run.
#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

mod agenda;
mod agents;
mod alerts;
mod ambience;
#[cfg(windows)]
mod app;
mod band;
mod bubble;
mod call_apps;
mod calls;
mod camera;
mod capture;
mod chat;
mod claude_app;
mod clipboard;
mod codes;
mod config;
mod control_panel;
mod controls;
mod cover;
#[cfg(windows)]
mod devices;
mod diagnostic;
mod drawer;
mod explorer;
mod export;
#[cfg(windows)]
mod extras;
mod face;
#[cfg(windows)]
mod fonts;
mod home;
mod hotkeys;
#[cfg(windows)]
mod hub;
#[cfg(windows)]
mod icons;
mod ics;
#[cfg(windows)]
mod install;
mod json;
mod launcher;
mod levels;
mod logic;
mod look;
mod lyrics;
#[cfg(windows)]
mod media;
mod menu;
mod music;
mod net;
mod nightlight;
mod notifications;
mod obs;
mod ocr;
#[cfg(windows)]
mod panel;
mod panes;
mod paste;
mod perf;
mod phone;
#[cfg(windows)]
mod phone_link;
mod pick_app;
#[cfg(windows)]
mod picture;
mod plans;
mod privacy;
mod prompt;
mod record;
mod reminders;
#[cfg(windows)]
mod render;
mod rest;
mod scripts;
mod settings;
mod shelf;
#[cfg(windows)]
mod sound;
mod start;
#[cfg(windows)]
mod startup;
mod store;
mod switcher;
mod taskbar;
mod thumbs;
#[cfg(windows)]
mod tray_icon;
mod update;
mod wallpaper;
#[cfg(windows)]
mod webview;
mod when;
mod widgets;
#[cfg(windows)]
mod windows_search;
#[cfg(windows)]
mod windows_start;

/// One line in %TEMP%\orbit.log: problems, and frame timings with --demo.
#[cfg(windows)]
fn log(line: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("orbit.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}

#[cfg(windows)]
fn report<E: std::fmt::Display>(name: &str, result: Result<(), E>) {
    if let Err(e) = result {
        log(&format!("{name}: {e}"));
    }
}

fn main() {
    // Before any window, those of the probes included: Windows would stretch them.
    #[cfg(windows)]
    let _ = unsafe {
        use windows::Win32::UI::HiDpi::*;
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
    };
    #[cfg(windows)]
    if let Some(code) = scripts::command_line() {
        std::process::exit(code);
    }
    #[cfg(windows)]
    if let Some(code) = plans::command_line() {
        std::process::exit(code);
    }
    #[cfg(windows)]
    if let Some(code) = taskbar::guard::command_line() {
        std::process::exit(code);
    }
    #[cfg(windows)]
    if let Some(code) = bubble::command_line() {
        std::process::exit(code);
    }
    #[cfg(windows)]
    if let Some(code) = install::command_line() {
        std::process::exit(code);
    }
    #[cfg(windows)]
    if install::start() {
        return;
    }
    #[cfg(windows)]
    ambience::from_command_line();
    #[cfg(windows)]
    match std::env::args().nth(1).as_deref() {
        Some("--diagnostic") => return report("diagnostic", diagnostic::write().map(drop)),
        Some("--probe-scripts") => return report("scripts", scripts::probe()),
        Some("--probe-panel") => return report("panel", panel::probe()),
        Some("--probe-menu") => return report("menu", menu::probe()),
        Some("--probe-start") => return report("start", start::probe()),
        Some("--probe-panes") => return report("panes", panes::probe()),
        Some("--probe-chat") => return chat::probe(),
        Some("--probe-notifications") => return notifications::probe(),
        Some("--probe-controls") => return controls::probe(),
        Some("--probe-media") => return media::probe(),
        Some("--probe-memory") => return hub::probe_memory(),
        Some("--probe-bubble") => return bubble::probe(),
        Some("--probe-calls") => return calls::probe(),
        Some("--probe-call-apps") => {
            return match std::env::args().nth(2).as_deref() {
                Some("ring") => call_apps::watch(),
                _ => call_apps::probe(),
            };
        }
        Some("--probe-claude-app") => return claude_app::probe(),
        Some("--probe-settings") => return report("settings", settings::probe()),
        Some("--probe-looks") => return report("looks", render::probe()),
        Some("--probe-drawing") => return report("drawing", render::probe_drawing()),
        Some("--probe-sound") => return report("sound", sound::probe()),
        Some("--probe-capture") => return report("capture", capture::probe()),
        Some("--probe-hotkeys") => return hotkeys::probe(),
        Some("--probe-paste") => return report("copies", paste::probe()),
        Some("--probe-pick-app") => return report("app list", pick_app::probe()),
        Some("--probe-launcher") => return report("launcher", launcher::probe()),
        Some("--probe-control-panel") => return report("control panel", control_panel::probe()),
        Some("--probe-record") => {
            if let Some(screen) = capture::pointer_screen() {
                record::probe(screen.monitor);
            }
            return;
        }
        Some("--probe-band") => return report("band", band::probe()),
        Some("--probe-explorer") => return explorer::probe(),
        Some("--probe-windows-search") => return windows_search::probe(),
        Some("--probe-windows-start") => return windows_start::probe(),
        Some("--probe-export") => return report("export", export::probe()),
        Some("--probe-obs") => return report("obs", obs::probe()),
        Some("--probe-taskbar") => return taskbar::probe(),
        Some("--probe-bar") => return report("bar pictures", taskbar::probe_pictures()),
        Some("--probe-quick") => return report("quick settings", taskbar::quick::probe()),
        Some("--probe-progress") => return taskbar::progress::probe(),
        Some("--probe-tray") => return taskbar::tray_host::probe(),
        Some("--probe-widgets") => return widgets::probe(),
        Some("--probe-reminders") => return report("reminders", reminders::probe()),
        Some("--probe-agenda") => return report("agenda", agenda::probe()),
        Some("--probe-wallpaper") => return wallpaper::probe(),
        Some("--probe-switcher") => return switcher::probe(),
        Some("--probe-drawer") => return report("drawer", drawer::probe()),
        Some("--probe-phone") => return phone::probe(),
        Some("--probe-plans") => return plans::probe(),
        Some("--probe-update") => return report("updates", update::probe()),
        _ => {}
    }
    #[cfg(windows)]
    if let Err(e) = app::run() {
        log(&format!("stopped: {e}"));
        app::show_error(&e);
    }
    #[cfg(not(windows))]
    eprintln!("orbit runs on Windows only");
}
