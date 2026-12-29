#![windows_subsystem = "windows"]

mod anim;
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
    let cfg = load_config();
    let mon = win_util::target_dock_monitor(true);
    let eff_dpi = win_util::compute_effective_dpi_for_monitor(mon.work, mon.dpi);
    let dims = anim::dims_for_edge(cfg.dock_edge);
    let (dock_rc, fx_side) = win_util::compute_docked_shell_rect(
        mon.work,
        eff_dpi,
        cfg.dock_edge,
        cfg.dock_offset_dip,
        dims.expanded_w,
        dims.expanded_h,
        dims.expanded_w,
        dims.expanded_h,
    );
    println!(
        "Target monitor: {} | dock={:?} ({:?}) | rect=({}, {}, {}x{}) | dpi={} | eff_dpi={:.1} ({:.2}x)",
        if !mon.is_primary {
            "secondary"
        } else {
            "primary (fallback)"
        },
        cfg.dock_edge,
        fx_side,
        dock_rc.left,
        dock_rc.top,
        dock_rc.right - dock_rc.left,
        dock_rc.bottom - dock_rc.top,
        mon.dpi,
        eff_dpi,
        eff_dpi / 96.0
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

fn install_panic_hook() {
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f %:z");
        let pid = std::process::id();
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("<unnamed>");
        let thread_id = thread.id();
        let location = match info.location() {
            Some(loc) => format!("{}:{}:{}", loc.file(), loc.line(), loc.column()),
            None => "<unknown>".to_string(),
        };
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "<non-string panic payload>".to_string()
        };
        let backtrace = std::backtrace::Backtrace::force_capture();
        let entry = format!(
            "[{ts}] PANIC pid={pid} thread={thread_name} ({thread_id:?}) at {location}\n  message: {payload}\n  backtrace:\n{backtrace}\n"
        );
        model::append_crash_log(&entry);
        prev_hook(info);
    }));
}

fn main() {
    install_panic_hook();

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
