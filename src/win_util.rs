use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{BOOL, HANDLE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, EnumDisplayMonitors, GetDC, GetMonitorInfoW,
    MonitorFromWindow, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC,
    HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Threading::{
    AttachThreadInput, CreateMutexW, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, VIRTUAL_KEY, VK_A, VK_CONTROL, VK_K,
    VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, EnumWindows, GetForegroundWindow, GetWindowLongW, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
    ShowWindow, GWL_EXSTYLE, HICON, ICONINFO, SW_RESTORE, WS_EX_TOOLWINDOW,
};

const MONITORINFOF_PRIMARY: u32 = 1;

#[derive(Debug, Clone, Copy)]
pub struct MonitorInfoData {
    pub work: RECT,
    pub is_primary: bool,
    pub dpi: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct SidebarPlacement {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub dpi: u32,
    pub eff_dpi: f32,
    pub is_secondary: bool,
}

unsafe extern "system" fn enum_monitors_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let list = &mut *(data.0 as *mut Vec<MonitorInfoData>);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(hmon, &mut mi).as_bool() {
        let mut dpi_x: u32 = 96;
        let mut dpi_y: u32 = 96;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        list.push(MonitorInfoData {
            work: mi.rcWork,
            is_primary: (mi.dwFlags & MONITORINFOF_PRIMARY) != 0,
            dpi: dpi_x.max(96),
        });
    }
    BOOL(1)
}

pub fn list_monitors() -> Vec<MonitorInfoData> {
    let mut list: Vec<MonitorInfoData> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(enum_monitors_proc),
            LPARAM(&mut list as *mut _ as isize),
        );
    }
    list
}

pub fn has_secondary_monitor() -> bool {
    list_monitors().iter().any(|m| !m.is_primary)
}

pub fn is_rect_on_secondary_monitor(x: i32, y: i32, w: i32, h: i32) -> bool {
    let monitors = list_monitors();
    let right = x + w;
    let bottom = y + h;
    let mut best_area: i64 = 0;
    let mut best_is_primary = true;
    for m in monitors {
        let ow = (right.min(m.work.right) - x.max(m.work.left)).max(0) as i64;
        let oh = (bottom.min(m.work.bottom) - y.max(m.work.top)).max(0) as i64;
        let area = ow * oh;
        if area > best_area {
            best_area = area;
            best_is_primary = m.is_primary;
        }
    }
    best_area > 0 && !best_is_primary
}

pub fn compute_effective_dpi_for_monitor(work: RECT, os_dpi: u32) -> f32 {
    let os_scale = (os_dpi.max(96) as f32) / 96.0;
    let work_h = (work.bottom - work.top).max(400) as f32;
    let work_h_dip = work_h / os_scale;
    let height_boost = ((work_h_dip / 786.0).sqrt() * 1.08).clamp(1.0, 1.38);
    (96.0 * os_scale * height_boost).clamp(96.0, 240.0)
}

pub fn effective_dpi_for_window(hwnd: HWND) -> f32 {
    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if !hmon.0.is_null() {
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                let mut dpi_x: u32 = 96;
                let mut dpi_y: u32 = 96;
                let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
                return compute_effective_dpi_for_monitor(mi.rcWork, dpi_x);
            }
        }
    }
    96.0 * 1.08
}

pub fn clamp_rect_to_nearest_monitor(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> Option<(i32, i32, i32, i32)> {
    clamp_rect_to_nearest_monitor_with_min_h(x, y, w, h, 200)
}

pub fn clamp_rect_to_nearest_monitor_with_min_h(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    min_h: i32,
) -> Option<(i32, i32, i32, i32)> {
    let monitors = list_monitors();
    clamp_rect_against_monitors(&monitors, x, y, w, h, min_h)
}

fn clamp_rect_against_monitors(
    monitors: &[MonitorInfoData],
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    min_h: i32,
) -> Option<(i32, i32, i32, i32)> {
    if monitors.is_empty() {
        return None;
    }
    let right = x + w;
    let bottom = y + h;
    let mut best = monitors[0];
    let mut best_area: i64 = -1;
    for m in monitors {
        let ow = (right.min(m.work.right) - x.max(m.work.left)).max(0) as i64;
        let oh = (bottom.min(m.work.bottom) - y.max(m.work.top)).max(0) as i64;
        let area = ow * oh;
        if area > best_area || (area == best_area && m.is_primary) {
            best_area = area;
            best = *m;
        }
    }
    let work_w = (best.work.right - best.work.left).max(200);
    let work_h = (best.work.bottom - best.work.top).max(min_h.max(40));
    let nw = w.min(work_w).max(160.min(work_w));
    let nh = h.min(work_h).max(min_h.min(work_h));
    let nx = x.clamp(best.work.left, (best.work.right - nw).max(best.work.left));
    let ny = y.clamp(best.work.top, (best.work.bottom - nh).max(best.work.top));
    if (nx, ny, nw, nh) != (x, y, w, h) {
        Some((nx, ny, nw, nh))
    } else {
        None
    }
}

pub fn default_secondary_right_rect() -> SidebarPlacement {
    let monitors = list_monitors();
    let chosen = monitors
        .iter()
        .find(|m| !m.is_primary)
        .or_else(|| monitors.first())
        .copied();

    let Some(m) = chosen else {
        return SidebarPlacement {
            x: 100,
            y: 100,
            width: 290,
            height: 700,
            dpi: 96,
            eff_dpi: 96.0 * 1.08,
            is_secondary: false,
        };
    };

    let work_w = (m.work.right - m.work.left).max(400);
    let work_h = (m.work.bottom - m.work.top).max(400);
    let eff_dpi = compute_effective_dpi_for_monitor(m.work, m.dpi);
    let eff_scale = eff_dpi / 96.0;
    let desired_w = (290.0 * eff_scale).round() as i32;
    let max_w = ((work_w as f32) * 0.28).round() as i32;
    let min_w = (240.0 * eff_scale).round() as i32;
    let width = desired_w.min(max_w).max(min_w.min(work_w));
    let margin = (8.0 * eff_scale).round() as i32;
    let x = m.work.right - width - margin;
    let y = m.work.top + margin;
    let height = (work_h - 2 * margin).max(300);

    SidebarPlacement {
        x,
        y,
        width,
        height,
        dpi: m.dpi,
        eff_dpi,
        is_secondary: !m.is_primary,
    }
}

pub fn rect_intersects_any_monitor(x: i32, y: i32, w: i32, h: i32) -> bool {
    let monitors = list_monitors();
    if monitors.is_empty() {
        return true;
    }
    let right = x + w;
    let bottom = y + h;
    let min_w = w.min(80).max(24);
    let min_h = h.min(80).max(24);
    for m in monitors {
        let overlap_w = right.min(m.work.right) - x.max(m.work.left);
        let overlap_h = bottom.min(m.work.bottom) - y.max(m.work.top);
        if overlap_w >= min_w && overlap_h >= min_h {
            return true;
        }
    }
    false
}

struct WindowCandidate {
    hwnd: HWND,
    title: String,
}

struct EnumWindowsCtx {
    candidates: Vec<WindowCandidate>,
}

fn process_image_name_is_antigravity(pid: u32) -> bool {
    unsafe {
        let Ok(proc_handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            proc_handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(proc_handle);
        if !ok {
            return false;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let exe = path.rsplit('\\').next().unwrap_or(&path);
        exe.eq_ignore_ascii_case("Antigravity.exe")
    }
}

unsafe extern "system" fn enum_agy_windows(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
        return BOOL(1);
    }
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 || !process_image_name_is_antigravity(pid) {
        return BOOL(1);
    }
    let title_len = GetWindowTextLengthW(hwnd);
    if title_len <= 0 {
        return BOOL(1);
    }
    let mut title_buf = vec![0u16; (title_len + 1) as usize];
    let copied = GetWindowTextW(hwnd, &mut title_buf);
    let title = String::from_utf16_lossy(&title_buf[..copied.max(0) as usize]);

    let ctx = &mut *(lparam.0 as *mut EnumWindowsCtx);
    ctx.candidates.push(WindowCandidate { hwnd, title });
    BOOL(1)
}

static JUMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn sanitize_jump_query(raw: &str) -> Option<String> {
    let replaced: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim();
    if trimmed.is_empty() {
        return None;
    }
    let capped: String = trimmed.chars().take(48).collect();
    let final_s = capped.trim();
    if final_s.is_empty() {
        None
    } else {
        Some(final_s.to_string())
    }
}

fn make_vk_input(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) as u16 };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_key_combo(modifier: VIRTUAL_KEY, key: VIRTUAL_KEY) {
    let mod_down = [make_vk_input(modifier, KEYBD_EVENT_FLAGS(0))];
    let key_down = [make_vk_input(key, KEYBD_EVENT_FLAGS(0))];
    let key_up = [make_vk_input(key, KEYEVENTF_KEYUP)];
    let mod_up = [make_vk_input(modifier, KEYEVENTF_KEYUP)];
    unsafe {
        let _ = SendInput(&mod_down, std::mem::size_of::<INPUT>() as i32);
    }
    thread::sleep(Duration::from_millis(12));
    unsafe {
        let _ = SendInput(&key_down, std::mem::size_of::<INPUT>() as i32);
    }
    thread::sleep(Duration::from_millis(18));
    unsafe {
        let _ = SendInput(&key_up, std::mem::size_of::<INPUT>() as i32);
    }
    thread::sleep(Duration::from_millis(12));
    unsafe {
        let _ = SendInput(&mod_up, std::mem::size_of::<INPUT>() as i32);
    }
}

fn send_single_key(key: VIRTUAL_KEY) {
    let down = [make_vk_input(key, KEYBD_EVENT_FLAGS(0))];
    let up = [make_vk_input(key, KEYEVENTF_KEYUP)];
    unsafe {
        let _ = SendInput(&down, std::mem::size_of::<INPUT>() as i32);
    }
    thread::sleep(Duration::from_millis(30));
    unsafe {
        let _ = SendInput(&up, std::mem::size_of::<INPUT>() as i32);
    }
}

fn send_unicode_text(text: &str) {
    let mut events = Vec::with_capacity(text.len() * 2);
    for code in text.encode_utf16() {
        events.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: code,
                    dwFlags: KEYEVENTF_UNICODE,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
        events.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: code,
                    dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    for chunk in events.chunks(16) {
        unsafe {
            let _ = SendInput(chunk, std::mem::size_of::<INPUT>() as i32);
        }
        thread::sleep(Duration::from_millis(6));
    }
}

pub fn focus_antigravity_window(conversation_hint: Option<&str>) -> Option<HWND> {
    let mut ctx = EnumWindowsCtx {
        candidates: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_agy_windows),
            LPARAM(&mut ctx as *mut _ as isize),
        );
    }
    if ctx.candidates.is_empty() {
        return None;
    }

    let chosen = if let Some(hint) = conversation_hint.filter(|s| !s.is_empty()) {
        let hint_lower = hint.to_lowercase();
        ctx.candidates
            .iter()
            .find(|c| c.title.to_lowercase().contains(&hint_lower))
            .unwrap_or(&ctx.candidates[0])
    } else {
        &ctx.candidates[0]
    };

    unsafe {
        if IsIconic(chosen.hwnd).as_bool() {
            let _ = ShowWindow(chosen.hwnd, SW_RESTORE);
        }
        let fg = GetForegroundWindow();
        if fg == chosen.hwnd {
            return Some(chosen.hwnd);
        }
        if SetForegroundWindow(chosen.hwnd).as_bool() {
            return Some(chosen.hwnd);
        }
        let fg_tid = if !fg.0.is_null() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let cur_tid = GetCurrentThreadId();
        if fg_tid != 0 && fg_tid != cur_tid {
            let _ = AttachThreadInput(cur_tid, fg_tid, true);
            let ok = SetForegroundWindow(chosen.hwnd).as_bool();
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
            if ok {
                return Some(chosen.hwnd);
            }
        }
    }
    None
}

pub fn jump_to_antigravity_conversation(
    conversation_hint: Option<&str>,
    auto_jump: bool,
    enter_delay_ms: u64,
) -> bool {
    let Some(target_hwnd) = focus_antigravity_window(conversation_hint) else {
        return false;
    };
    if !auto_jump {
        return true;
    }
    let Some(query) = conversation_hint.and_then(sanitize_jump_query) else {
        return true;
    };
    let enter_delay = enter_delay_ms.clamp(200, 5000);

    let seq = JUMP_SEQ.fetch_add(1, Ordering::AcqRel) + 1;
    let target_raw = target_hwnd.0 as isize;
    thread::spawn(move || {
        let target = HWND(target_raw as *mut c_void);
        let is_still_target = || unsafe {
            JUMP_SEQ.load(Ordering::Acquire) == seq && GetForegroundWindow() == target
        };

        let mut focused = false;
        for _ in 0..20 {
            if JUMP_SEQ.load(Ordering::Acquire) != seq {
                return;
            }
            if unsafe { GetForegroundWindow() == target } {
                focused = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        if !focused {
            return;
        }

        thread::sleep(Duration::from_millis(60));
        if !is_still_target() {
            return;
        }
        send_key_combo(VK_CONTROL, VK_K);

        thread::sleep(Duration::from_millis(220));
        if !is_still_target() {
            return;
        }
        send_key_combo(VK_CONTROL, VK_A);

        thread::sleep(Duration::from_millis(40));
        if !is_still_target() {
            return;
        }
        send_unicode_text(&query);

        thread::sleep(Duration::from_millis(enter_delay));
        if !is_still_target() {
            return;
        }
        send_single_key(VK_RETURN);
    });

    true
}

pub fn copy_to_clipboard(hwnd: HWND, text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        if OpenClipboard(hwnd).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) else {
            let _ = CloseClipboard();
            return false;
        };
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = CloseClipboard();
            return false;
        }
        ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, ptr as *mut u8, byte_len);
        let _ = GlobalUnlock(hmem);
        const CF_UNICODETEXT_VAL: u32 = 13;
        let ok = SetClipboardData(CF_UNICODETEXT_VAL, HANDLE(hmem.0)).is_ok();
        let _ = CloseClipboard();
        ok
    }
}

pub fn acquire_single_instance_mutex() -> Option<HANDLE> {
    let name: Vec<u16> = "Local\\AgyNotifBarSingleInstance"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let handle = CreateMutexW(None, false, PCWSTR(name.as_ptr())).ok()?;
        let err = windows::Win32::Foundation::GetLastError();
        if err == windows::Win32::Foundation::ERROR_ALREADY_EXISTS {
            let _ = windows::Win32::Foundation::CloseHandle(handle);
            return None;
        }
        Some(handle)
    }
}

/// Procedurally builds a crisp 32x32 RGBA tray icon (dark rounded square with amber/emerald ring).
pub fn create_tray_icon() -> Option<HICON> {
    const SIZE: i32 = 32;
    let mut pixels = vec![0u32; (SIZE * SIZE) as usize];

    for y in 0..SIZE {
        for x in 0..SIZE {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let dx = (fx - 16.0).abs();
            let dy = (fy - 16.0).abs();
            let corner_r = 7.0;
            let half = 14.5;
            let qx = (dx - (half - corner_r)).max(0.0);
            let qy = (dy - (half - corner_r)).max(0.0);
            let sd_rect = (qx * qx + qy * qy).sqrt() + (dx - (half - corner_r)).min(0.0).max(dy - (half - corner_r)) - corner_r;

            let idx = (y * SIZE + x) as usize;
            if sd_rect <= 0.0 {
                let mut color: u32 = 0xFF1A1E28; // dark slate fill
                let dist = ((fx - 16.0).powi(2) + (fy - 16.0).powi(2)).sqrt();
                if (6.5..=9.8).contains(&dist) {
                    // Amber upper-left arc, emerald lower-right arc
                    color = if fx + fy < 32.0 {
                        0xFFF59E0B
                    } else {
                        0xFF22C55E
                    };
                } else if dist < 3.6 {
                    color = 0xFFF3F4F6;
                } else if sd_rect > -1.3 {
                    color = 0xFF333B4D;
                }
                pixels[idx] = color;
            }
        }
    }

    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE,
                biHeight: -SIZE, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let hdc = GetDC(HWND::default());
        let mut bits: *mut c_void = ptr::null_mut();
        let Ok(hbm_color) = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            ReleaseDC(HWND::default(), hdc);
            return None;
        };
        ReleaseDC(HWND::default(), hdc);

        if !bits.is_null() {
            ptr::copy_nonoverlapping(
                pixels.as_ptr() as *const u8,
                bits as *mut u8,
                pixels.len() * 4,
            );
        }

        let mask_bytes = vec![0u8; ((SIZE * SIZE) / 8) as usize];
        let hbm_mask = CreateBitmap(SIZE, SIZE, 1, 1, Some(mask_bytes.as_ptr() as *const c_void));

        let ii = ICONINFO {
            fIcon: BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&ii).ok();
        let _ = DeleteObject(hbm_color);
        let _ = DeleteObject(hbm_mask);
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_dpi_scales_by_os_dpi_and_height() {
        let sec = RECT {
            left: 168,
            top: 1440,
            right: 1280,
            bottom: 1440 + 786,
        };
        let eff_sec = compute_effective_dpi_for_monitor(sec, 96);
        assert!(
            (eff_sec - 103.68).abs() < 0.5,
            "expected ~103.7 on secondary, got {eff_sec}"
        );

        let pri = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1380,
        };
        let eff_pri = compute_effective_dpi_for_monitor(pri, 120);
        assert!(
            eff_pri > 140.0 && eff_pri < 170.0,
            "expected ~153.6 on 2K 125%, got {eff_pri}"
        );

        let uhd = RECT {
            left: 0,
            top: 0,
            right: 3840,
            bottom: 2100,
        };
        let eff_4k = compute_effective_dpi_for_monitor(uhd, 144);
        assert!(
            (96.0..=240.0).contains(&eff_4k) && eff_4k > eff_pri,
            "expected > primary and clamped <= 240 on 4K 150%, got {eff_4k}"
        );
    }

    #[test]
    fn sanitize_jump_query_strips_controls_and_caps_len() {
        assert_eq!(sanitize_jump_query("  \n\t  "), None);
        assert_eq!(
            sanitize_jump_query("  Hello\n\tWorld\r\n  "),
            Some("Hello World".to_string())
        );
        let long = "一二三四五六七八九十".repeat(6);
        let res = sanitize_jump_query(&long).unwrap();
        assert_eq!(res.chars().count(), 48);
    }

    #[test]
    fn clamp_with_collapsed_min_h_preserves_compact_height() {
        let monitors = vec![MonitorInfoData {
            work: RECT {
                left: 0,
                top: 0,
                right: 1112,
                bottom: 786,
            },
            is_primary: true,
            dpi: 96,
        }];
        assert_eq!(
            clamp_rect_against_monitors(&monitors, 820, 10, 264, 62, 62),
            None
        );
        assert_eq!(
            clamp_rect_against_monitors(&monitors, 900, 10, 264, 62, 62),
            Some((848, 10, 264, 62))
        );
        assert_eq!(
            clamp_rect_against_monitors(&monitors, 820, 10, 264, 62, 200),
            Some((820, 10, 264, 200))
        );
    }
}
