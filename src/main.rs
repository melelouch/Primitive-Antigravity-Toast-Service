#![windows_subsystem = "windows"]

mod model;
mod transcript;
mod ui;
mod win_util;
mod wpn;

use chrono::Utc;
use model::{format_relative_time, load_config, load_history, NotifKind};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};

fn run_check() -> i32 {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
    let placement = win_util::default_secondary_right_rect();
    println!(
        "Target monitor: {} | rect=({}, {}, {}x{}) | dpi={} | eff_dpi={:.1} ({:.2}x)",
        if placement.is_secondary {
            "secondary"
        } else {
            "primary (fallback)"
        },
        placement.x,
        placement.y,
        placement.width,
        placement.height,
        placement.dpi,
        placement.eff_dpi,
        placement.eff_dpi / 96.0
    );

    match wpn::fetch_notifications() {
        Ok(items) => {
            let now = Utc::now().timestamp();
            let agy_items: Vec<_> = items.iter().filter(|i| i.is_antigravity()).collect();
            let approvals = agy_items
                .iter()
                .filter(|i| i.kind == NotifKind::Approval)
                .count();
            let finished = agy_items
                .iter()
                .filter(|i| i.kind == NotifKind::Finished)
                .count();
            println!(
                "Fetched {} Antigravity toast(s) ({} approval, {} finished)",
                agy_items.len(),
                approvals,
                finished
            );
            for (idx, item) in agy_items.iter().take(5).enumerate() {
                let rel = format_relative_time(item.arrival_unix_secs, now);
                let read_tag = if item.read { "已读" } else { "未读" };
                let cid_part = match item.conversation_id.as_deref() {
                    Some(c) if !c.is_empty() => {
                        let short: String = c.chars().take(8).collect();
                        format!(" | id={short}")
                    }
                    _ => String::new(),
                };
                let hint_part = match item.conversation_hint.as_deref() {
                    Some(h) if !h.is_empty() => format!(" | hint={h}"),
                    _ => String::new(),
                };
                println!(
                    "  [{}] [{}] {:?} | {} | {} | {}{}{}",
                    idx + 1,
                    read_tag,
                    item.kind,
                    item.badge,
                    rel,
                    item.title.chars().take(60).collect::<String>(),
                    cid_part,
                    hint_part
                );
            }
            0
        }
        Err(err) => {
            eprintln!("Failed to read wpndatabase.db: {err}");
            1
        }
    }
}

fn main() {
    if std::env::args().any(|a| a == "--check") {
        let code = run_check();
        std::process::exit(code);
    }

    let Some(_mutex) = win_util::acquire_single_instance_mutex() else {
        unsafe {
            if let Ok(hwnd) = FindWindowW(ui::WINDOW_CLASS_NAME, None) {
                if !hwnd.0.is_null() {
                    let _ = PostMessageW(hwnd, ui::WM_APP_SHOW_WINDOW, WPARAM(0), LPARAM(0));
                }
            }
        }
        return;
    };

    let config = load_config();
    let history = load_history();
    let shared = Arc::new(Mutex::new(wpn::SharedState { history }));
    let force_refresh = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::new(AtomicBool::new(false));

    let _ = ui::run(config, shared, force_refresh, stop_flag);
}
