use crate::model::{
    format_relative_time, save_config, save_history, AppConfig, NotifItem, NotifKind,
};
use crate::win_util::{
    clamp_rect_to_nearest_monitor, clamp_rect_to_nearest_monitor_with_min_h, copy_to_clipboard,
    create_tray_icon, default_secondary_right_rect, effective_dpi_for_window,
    has_secondary_monitor, is_rect_on_secondary_monitor, jump_to_antigravity_conversation,
    rect_intersects_any_monitor,
};
use crate::wpn::{SharedState, WM_APP_NOTIFS_UPDATED};
use chrono::Utc;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
    D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1PathGeometry,
    ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING, DWRITE_WORD_WRAPPING_EMERGENCY_BREAK, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, ScreenToClient, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos, GetMessageW, GetWindowRect,
    IsWindowVisible, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassW, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TrackPopupMenu,
    TranslateMessage, GWLP_USERDATA, HICON, HTCAPTION, HTCLIENT, HWND_NOTOPMOST, HWND_TOPMOST,
    IDC_ARROW, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, MF_CHECKED, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, MSG, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_SHOW, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_APP, WM_CAPTURECHANGED, WM_COMMAND, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR,
    WM_SIZE, WM_TIMER, WNDCLASSW, WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

pub const WINDOW_CLASS_NAME: PCWSTR = w!("AgyNotifBarWindow");
pub const WM_APP_SHOW_WINDOW: u32 = WM_APP + 2;
const WM_TRAY_ICON: u32 = WM_APP + 10;

const TIMER_REFRESH_TIME: usize = 1;
const TIMER_HIDE_TOAST: usize = 2;
const TIMER_DISPLAY_CHANGE: usize = 3;

const TRAY_ID: u32 = 1;
const CMD_TOGGLE_VISIBLE: usize = 1001;
const CMD_DOCK_SECONDARY: usize = 1002;
const CMD_TOGGLE_TOPMOST: usize = 1003;
const CMD_REFRESH_NOW: usize = 1005;
const CMD_CLEAR_ALL: usize = 1006;
const CMD_QUIT: usize = 1007;
const CMD_MARK_ALL_READ: usize = 1008;
const CMD_TOGGLE_AUTO_JUMP: usize = 1009;
const CMD_TOGGLE_COLLAPSE: usize = 1010;

const BAND1_H: f32 = 58.0;
const COLLAPSED_H: f32 = 58.0;
const HEADER_H: f32 = 94.0;
const FOOTER_H: f32 = 30.5;
const FOOTER_BAR_H: f32 = 2.5;
const RESIZE_BORDER: f32 = 6.0;
const CARD_PAD_X: f32 = 10.0;
const CARD_GAP: f32 = 9.0;
const LIST_PAD_TOP: f32 = 10.0;
const LIST_PAD_BOTTOM: f32 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeaderBtn {
    AutoJump,
    Pin,
    Clear,
    Collapse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResizeEdge {
    None,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Debug, Clone)]
struct RectF {
    l: f32,
    t: f32,
    r: f32,
    b: f32,
}

impl RectF {
    fn new(l: f32, t: f32, r: f32, b: f32) -> Self {
        Self { l, t, r, b }
    }
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.l && x <= self.r && y >= self.t && y <= self.b
    }
    fn to_d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.l,
            top: self.t,
            right: self.r,
            bottom: self.b,
        }
    }
}

#[derive(Debug, Clone)]
struct CardHit {
    key: String,
    kind: NotifKind,
    body: String,
    arrival_unix_secs: i64,
    conversation_hint: Option<String>,
    copy_text: String,
    rect: RectF,
    dismiss_rect: RectF,
    toggle_read_rect: RectF,
}

#[derive(Debug, Clone)]
struct HeaderBtnHit {
    btn: HeaderBtn,
    rect: RectF,
}

struct AppState {
    hwnd: HWND,
    eff_dpi: f32,
    config: AppConfig,
    shared: Arc<Mutex<SharedState>>,
    force_refresh: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    tray_icon: Option<HICON>,

    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    render_target: Option<ID2D1HwndRenderTarget>,

    fmt_mono_kicker: IDWriteTextFormat,
    fmt_header_title: IDWriteTextFormat,
    fmt_btn: IDWriteTextFormat,
    fmt_mono_code: IDWriteTextFormat,
    fmt_time: IDWriteTextFormat,
    fmt_title: IDWriteTextFormat,
    fmt_body: IDWriteTextFormat,
    fmt_mono_body: IDWriteTextFormat,
    fmt_empty_title: IDWriteTextFormat,
    fmt_empty_sub: IDWriteTextFormat,
    fmt_close: IDWriteTextFormat,
    fmt_unread: IDWriteTextFormat,
    fmt_card_log: IDWriteTextFormat,
    fmt_card_bracket: IDWriteTextFormat,
    fmt_bay_count: IDWriteTextFormat,
    fmt_bay_kicker: IDWriteTextFormat,
    fmt_collapsed_status: IDWriteTextFormat,
    fmt_footer: IDWriteTextFormat,
    fmt_footer_bold: IDWriteTextFormat,

    collapsed: bool,
    expanded_height_px: i32,
    known_visible_keys: HashSet<String>,

    scroll_y: f32,
    max_scroll_y: f32,
    hover_x: f32,
    hover_y: f32,
    hover_inside: bool,
    toast_text: Option<String>,

    on_secondary: bool,
    relocated_from_secondary: bool,
    saved_secondary_rect: Option<(i32, i32, i32, i32)>,

    resizing: ResizeEdge,
    resize_start_cursor: POINT,
    resize_start_rect: RECT,

    header_hits: Vec<HeaderBtnHit>,
    card_hits: Vec<CardHit>,
}

fn color_hex(rgb: u32, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
        g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
        b: (rgb & 0xFF) as f32 / 255.0,
        a: alpha,
    }
}

fn make_text_format_named(
    dw: &IDWriteFactory,
    family: PCWSTR,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
    align: DWRITE_TEXT_ALIGNMENT,
    valign: DWRITE_PARAGRAPH_ALIGNMENT,
    ellipsis: bool,
    wrapping: DWRITE_WORD_WRAPPING,
) -> IDWriteTextFormat {
    unsafe {
        let fmt = dw
            .CreateTextFormat(
                family,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("zh-CN"),
            )
            .expect("create text format");
        let _ = fmt.SetTextAlignment(align);
        let _ = fmt.SetParagraphAlignment(valign);
        let _ = fmt.SetWordWrapping(wrapping);
        if ellipsis {
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            if let Ok(sign) = dw.CreateEllipsisTrimmingSign(&fmt) {
                let _ = fmt.SetTrimming(&trimming, &sign);
            }
        }
        fmt
    }
}

fn create_chamfer_rect_inset(
    factory: &ID2D1Factory,
    rect: &RectF,
    cut_tr: f32,
    inset: f32,
) -> Option<ID2D1PathGeometry> {
    let l = rect.l + inset;
    let t = rect.t + inset;
    let r = rect.r - inset;
    let b = rect.b - inset;
    if r <= l || b <= t {
        return None;
    }
    unsafe {
        let geo = factory.CreatePathGeometry().ok()?;
        let sink = geo.Open().ok()?;
        let c = cut_tr.min((r - l) * 0.4).min((b - t) * 0.4).max(0.0);
        sink.BeginFigure(D2D_POINT_2F { x: l, y: t }, D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLines(&[
            D2D_POINT_2F { x: r - c, y: t },
            D2D_POINT_2F { x: r, y: t + c },
            D2D_POINT_2F { x: r, y: b },
            D2D_POINT_2F { x: l, y: b },
        ]);
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        let _ = sink.Close();
        Some(geo)
    }
}

fn draw_window_frame(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    width: f32,
    height: f32,
    bay_top_x: f32,
    eff_dpi: f32,
    collapsed: bool,
) {
    let px1 = 96.0 / eff_dpi.max(96.0);
    let body_bottom = (height - FOOTER_BAR_H).max(0.0);
    let band1_right_end = if collapsed {
        body_bottom
    } else {
        BAND1_H.min(body_bottom)
    };

    unsafe {
        // Top edge: light-paper segment + dark-graphite segment (leaves 4px left bar & 24x24 hazard corner untouched)
        if bay_top_x > 4.0 {
            brush.SetColor(&color_hex(0xAEB4AF, 1.0));
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 4.0,
                    top: 0.0,
                    right: bay_top_x,
                    bottom: px1,
                },
                brush,
            );
        }
        let top_dark_end = (width - 24.0).max(bay_top_x);
        if top_dark_end > bay_top_x {
            brush.SetColor(&color_hex(0x363E47, 1.0));
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: bay_top_x,
                    top: 0.0,
                    right: top_dark_end,
                    bottom: px1,
                },
                brush,
            );
        }

        // Right edge: dark-graphite segment below 24x24 hazard corner
        if band1_right_end > 24.0 {
            brush.SetColor(&color_hex(0x363E47, 1.0));
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: width - px1,
                    top: 24.0,
                    right: width,
                    bottom: band1_right_end,
                },
                brush,
            );
        }

        if !collapsed && body_bottom > BAND1_H {
            // Expanded body left & right edges below Band 1 down to the bottom semantic bar
            brush.SetColor(&color_hex(0xAEB4AF, 1.0));
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: BAND1_H,
                    right: px1,
                    bottom: body_bottom,
                },
                brush,
            );
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: width - px1,
                    top: BAND1_H,
                    right: width,
                    bottom: body_bottom,
                },
                brush,
            );
        }
    }
}

fn fill_polygon(
    factory: &ID2D1Factory,
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    pts: &[D2D_POINT_2F],
) {
    if pts.len() < 3 {
        return;
    }
    unsafe {
        let Ok(geo) = factory.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = geo.Open() else {
            return;
        };
        sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLines(&pts[1..]);
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        let _ = sink.Close();
        rt.FillGeometry(&geo, brush, None);
    }
}

fn draw_hazard_corner(
    factory: &ID2D1Factory,
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    width: f32,
    size: f32,
) {
    unsafe {
        let x0 = width - size;
        // Fill upper-right triangle T: (x0, 0), (width, 0), (width, size)
        brush.SetColor(&color_hex(0x20262C, 0.98));
        fill_polygon(
            factory,
            rt,
            brush,
            &[
                D2D_POINT_2F { x: x0, y: 0.0 },
                D2D_POINT_2F { x: width, y: 0.0 },
                D2D_POINT_2F { x: width, y: size },
            ],
        );

        // True '/' hazard stripes (u + v = const), perpendicular to the hypotenuse.
        // u = x - x0 in [0, size], v = y in [0, size], inside T iff v <= u.
        // On hypotenuse (u == v): u = v = c * 0.5
        // On top edge (v == 0):   u = c  (for c <= size)
        // On right edge (u == S): v = c - size  (for c >= size)
        brush.SetColor(&color_hex(0xFFD802, 0.98));
        let p_hyp = |c: f32| D2D_POINT_2F {
            x: x0 + c * 0.5,
            y: c * 0.5,
        };
        let p_top = |c: f32| D2D_POINT_2F {
            x: x0 + c,
            y: 0.0,
        };
        let p_right = |c: f32| D2D_POINT_2F {
            x: width,
            y: c - size,
        };

        let max_c = size * 2.0;
        for &(raw_c0, raw_c1) in &[
            (0.0f32, 5.66f32),
            (11.31, 16.97),
            (22.63, 28.28),
            (33.94, 39.60),
            (45.25, 50.91),
            (56.57, 62.23),
        ] {
            let c0 = raw_c0.min(max_c);
            let c1 = raw_c1.min(max_c);
            if c1 <= c0 {
                continue;
            }
            if c1 <= size {
                fill_polygon(
                    factory,
                    rt,
                    brush,
                    &[p_hyp(c0), p_hyp(c1), p_top(c1), p_top(c0)],
                );
            } else if c0 >= size {
                fill_polygon(
                    factory,
                    rt,
                    brush,
                    &[p_hyp(c0), p_hyp(c1), p_right(c1), p_right(c0)],
                );
            } else {
                fill_polygon(
                    factory,
                    rt,
                    brush,
                    &[
                        p_hyp(c0),
                        p_hyp(c1),
                        p_right(c1),
                        D2D_POINT_2F { x: width, y: 0.0 },
                        p_top(c0),
                    ],
                );
            }
        }
    }
}

impl AppState {
    fn new(
        hwnd: HWND,
        eff_dpi: f32,
        config: AppConfig,
        shared: Arc<Mutex<SharedState>>,
        force_refresh: Arc<AtomicBool>,
        stop_flag: Arc<AtomicBool>,
        tray_icon: Option<HICON>,
    ) -> Self {
        let d2d_factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .expect("create d2d factory");
        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .expect("create dwrite factory");

        let yahei = w!("Microsoft YaHei UI");
        let consolas = w!("Consolas");

        let fmt_mono_kicker = make_text_format_named(
            &dwrite_factory,
            consolas,
            9.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let fmt_header_title = make_text_format_named(
            &dwrite_factory,
            yahei,
            16.5,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            true,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let fmt_btn = make_text_format_named(
            &dwrite_factory,
            yahei,
            11.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let fmt_mono_code = make_text_format_named(
            &dwrite_factory,
            consolas,
            9.5,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            true,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let fmt_time = make_text_format_named(
            &dwrite_factory,
            yahei,
            9.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let fmt_title = make_text_format_named(
            &dwrite_factory,
            yahei,
            12.5,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            true,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let fmt_body = make_text_format_named(
            &dwrite_factory,
            yahei,
            10.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            true,
            DWRITE_WORD_WRAPPING_EMERGENCY_BREAK,
        );
        let fmt_mono_body = make_text_format_named(
            &dwrite_factory,
            consolas,
            9.8,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            true,
            DWRITE_WORD_WRAPPING_EMERGENCY_BREAK,
        );
        let fmt_empty_title = make_text_format_named(
            &dwrite_factory,
            yahei,
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let fmt_empty_sub = make_text_format_named(
            &dwrite_factory,
            yahei,
            11.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let fmt_close = make_text_format_named(
            &dwrite_factory,
            yahei,
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let fmt_unread = make_text_format_named(
            &dwrite_factory,
            yahei,
            9.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let fmt_card_log = make_text_format_named(
            &dwrite_factory,
            consolas,
            8.2,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let fmt_card_bracket = make_text_format_named(
            &dwrite_factory,
            consolas,
            9.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let fmt_bay_count = make_text_format_named(
            &dwrite_factory,
            consolas,
            20.5,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let fmt_bay_kicker = make_text_format_named(
            &dwrite_factory,
            consolas,
            8.5,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let fmt_collapsed_status = make_text_format_named(
            &dwrite_factory,
            yahei,
            11.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            true,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let fmt_footer = make_text_format_named(
            &dwrite_factory,
            consolas,
            9.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let fmt_footer_bold = make_text_format_named(
            &dwrite_factory,
            consolas,
            9.0,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            DWRITE_WORD_WRAPPING_WRAP,
        );

        let mut this = Self {
            hwnd,
            eff_dpi: eff_dpi.max(96.0),
            config,
            shared,
            force_refresh,
            stop_flag,
            tray_icon,
            d2d_factory,
            dwrite_factory,
            render_target: None,
            fmt_mono_kicker,
            fmt_header_title,
            fmt_btn,
            fmt_mono_code,
            fmt_time,
            fmt_title,
            fmt_body,
            fmt_mono_body,
            fmt_empty_title,
            fmt_empty_sub,
            fmt_close,
            fmt_unread,
            fmt_card_log,
            fmt_card_bracket,
            fmt_bay_count,
            fmt_bay_kicker,
            fmt_collapsed_status,
            fmt_footer,
            fmt_footer_bold,
            collapsed: false,
            expanded_height_px: 700,
            known_visible_keys: HashSet::new(),
            scroll_y: 0.0,
            max_scroll_y: 0.0,
            hover_x: -1.0,
            hover_y: -1.0,
            hover_inside: false,
            toast_text: None,
            on_secondary: false,
            relocated_from_secondary: false,
            saved_secondary_rect: None,
            resizing: ResizeEdge::None,
            resize_start_cursor: POINT::default(),
            resize_start_rect: RECT::default(),
            header_hits: Vec::new(),
            card_hits: Vec::new(),
        };
        this.ensure_render_target();
        this
    }

    fn client_px(&self) -> (u32, u32) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        (
            (rc.right - rc.left).max(1) as u32,
            (rc.bottom - rc.top).max(1) as u32,
        )
    }

    fn px_to_dip(&self, px: f32) -> f32 {
        px * 96.0 / self.eff_dpi.max(96.0)
    }

    fn ensure_render_target(&mut self) {
        if self.render_target.is_some() {
            return;
        }
        let (w, h) = self.client_px();
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: self.eff_dpi,
            dpiY: self.eff_dpi,
            ..Default::default()
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd: self.hwnd,
            pixelSize: D2D_SIZE_U { width: w, height: h },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        if let Ok(rt) = unsafe { self.d2d_factory.CreateHwndRenderTarget(&props, &hwnd_props) } {
            unsafe {
                rt.SetDpi(self.eff_dpi, self.eff_dpi);
                rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
            }
            self.render_target = Some(rt);
        }
    }

    fn resize_render_target(&mut self, width_px: u32, height_px: u32) {
        if let Some(rt) = &self.render_target {
            let size = D2D_SIZE_U {
                width: width_px.max(1),
                height: height_px.max(1),
            };
            let _ = unsafe { rt.Resize(&size) };
        }
    }

    fn refresh_scale(&mut self) {
        let next = effective_dpi_for_window(self.hwnd).max(96.0);
        self.eff_dpi = next;
        if let Some(rt) = &self.render_target {
            unsafe {
                rt.SetDpi(next, next);
            }
        }
    }

    fn request_repaint(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn show_toast(&mut self, text: &str) {
        self.toast_text = Some(text.to_string());
        unsafe {
            let _ = SetTimer(self.hwnd, TIMER_HIDE_TOAST, 1500, None);
        }
        self.request_repaint();
    }

    fn collapsed_height_px(&self) -> i32 {
        (COLLAPSED_H * self.eff_dpi / 96.0).round() as i32
    }

    fn sync_known_visible_keys(&mut self) {
        self.known_visible_keys = self
            .visible_items()
            .into_iter()
            .map(|i| i.key)
            .collect();
    }

    fn collapse(&mut self) {
        if self.collapsed {
            return;
        }
        let mut rc = RECT::default();
        let ok = unsafe { GetWindowRect(self.hwnd, &mut rc).is_ok() };
        if !ok {
            return;
        }
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        let min_exp_h = (260.0 * self.eff_dpi / 96.0).round() as i32;
        self.expanded_height_px = h.max(min_exp_h);
        self.collapsed = true;
        let ch = self.collapsed_height_px();
        self.move_window_no_save(rc.left, rc.top, w, ch, true);
    }

    fn expand(&mut self) {
        if !self.collapsed {
            return;
        }
        let mut rc = RECT::default();
        let ok = unsafe { GetWindowRect(self.hwnd, &mut rc).is_ok() };
        if !ok {
            return;
        }
        let w = rc.right - rc.left;
        let min_exp_h = (260.0 * self.eff_dpi / 96.0).round() as i32;
        let target_h = self.expanded_height_px.max(min_exp_h);
        let (nx, ny, nw, nh) =
            clamp_rect_to_nearest_monitor(rc.left, rc.top, w, target_h)
                .unwrap_or((rc.left, rc.top, w, target_h));
        self.collapsed = false;
        self.move_window_no_save(nx, ny, nw, nh, true);
    }

    fn save_window_rect(&mut self) {
        let mut rc = RECT::default();
        unsafe {
            if GetWindowRect(self.hwnd, &mut rc).is_ok() {
                let w = rc.right - rc.left;
                let h = rc.bottom - rc.top;
                if self.collapsed {
                    if w >= 160 {
                        self.config.x = Some(rc.left);
                        self.config.y = Some(rc.top);
                        self.config.width = Some(w);
                        self.config.height = Some(self.expanded_height_px);
                        save_config(&self.config);
                    }
                } else if w >= 160 && h >= 200 {
                    self.expanded_height_px = h;
                    self.config.x = Some(rc.left);
                    self.config.y = Some(rc.top);
                    self.config.width = Some(w);
                    self.config.height = Some(h);
                    save_config(&self.config);
                }
            }
        }
    }

    fn apply_topmost(&self) {
        unsafe {
            let insert_after = if self.config.topmost {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            let _ = SetWindowPos(
                self.hwnd,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    fn move_window_no_save(&mut self, x: i32, y: i32, w: i32, h: i32, show: bool) {
        unsafe {
            let insert_after = if self.config.topmost {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            let mut flags = SWP_NOACTIVATE | SWP_FRAMECHANGED;
            if show {
                flags |= SWP_SHOWWINDOW;
            }
            let _ = SetWindowPos(self.hwnd, insert_after, x, y, w, h, flags);
            self.refresh_scale();
            let (cw, ch) = self.client_px();
            self.resize_render_target(cw, ch);
        }
        self.request_repaint();
    }

    fn ensure_on_screen(&mut self) {
        let mut rc = RECT::default();
        let ok = unsafe { GetWindowRect(self.hwnd, &mut rc).is_ok() };
        if !ok {
            return;
        }
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if !rect_intersects_any_monitor(rc.left, rc.top, w, h) {
            self.saved_secondary_rect = Some((rc.left, rc.top, w, h));
            self.relocated_from_secondary = true;
            let p = default_secondary_right_rect();
            let visible = unsafe { IsWindowVisible(self.hwnd).as_bool() };
            self.move_window_no_save(p.x, p.y, p.width, p.height, visible);
        }
    }

    fn handle_display_change(&mut self) {
        let mut rc = RECT::default();
        let ok = unsafe { GetWindowRect(self.hwnd, &mut rc).is_ok() };
        if !ok {
            return;
        }
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        let visible = unsafe { IsWindowVisible(self.hwnd).as_bool() };
        let has_sec = has_secondary_monitor();
        let on_screen = rect_intersects_any_monitor(rc.left, rc.top, w, h);
        let min_h = if self.collapsed {
            self.collapsed_height_px()
        } else {
            200
        };

        if !on_screen || (self.on_secondary && !has_sec) {
            if self.saved_secondary_rect.is_none() {
                self.saved_secondary_rect = Some((rc.left, rc.top, w, h));
            }
            self.relocated_from_secondary = true;
            self.on_secondary = false;
            let p = default_secondary_right_rect();
            let target_h = if self.collapsed {
                self.expanded_height_px = p.height;
                (COLLAPSED_H * p.eff_dpi / 96.0).round() as i32
            } else {
                self.expanded_height_px = p.height;
                p.height
            };
            self.move_window_no_save(p.x, p.y, p.width, target_h, visible);
        } else if self.relocated_from_secondary && has_sec {
            let (rx, ry, rw, rh) = match self.saved_secondary_rect {
                Some((sx, sy, sw, sh)) if is_rect_on_secondary_monitor(sx, sy, sw, sh) => {
                    (sx, sy, sw, sh)
                }
                _ => {
                    let p = default_secondary_right_rect();
                    (p.x, p.y, p.width, p.height)
                }
            };
            self.relocated_from_secondary = false;
            self.on_secondary = true;
            if self.collapsed {
                self.move_window_no_save(rx, ry, rw, self.collapsed_height_px(), visible);
            } else {
                self.expanded_height_px = rh;
                self.move_window_no_save(rx, ry, rw, rh, visible);
            }
        } else if let Some((nx, ny, nw, nh)) =
            clamp_rect_to_nearest_monitor_with_min_h(rc.left, rc.top, w, h, min_h)
        {
            self.move_window_no_save(nx, ny, nw, nh, visible);
        } else {
            self.refresh_scale();
            let (cw, ch) = self.client_px();
            self.resize_render_target(cw, ch);
            self.request_repaint();
        }
    }

    fn dock_to_secondary_right(&mut self) {
        let placement = default_secondary_right_rect();
        self.collapsed = false;
        self.expanded_height_px = placement.height;
        self.move_window_no_save(
            placement.x,
            placement.y,
            placement.width,
            placement.height,
            true,
        );
        self.on_secondary = is_rect_on_secondary_monitor(
            placement.x,
            placement.y,
            placement.width,
            placement.height,
        );
        self.relocated_from_secondary = false;
        self.saved_secondary_rect = if self.on_secondary {
            Some((placement.x, placement.y, placement.width, placement.height))
        } else {
            None
        };
        self.config.x = Some(placement.x);
        self.config.y = Some(placement.y);
        self.config.width = Some(placement.width);
        self.config.height = Some(placement.height);
        save_config(&self.config);
    }

    fn visible_items(&self) -> Vec<NotifItem> {
        let Ok(guard) = self.shared.lock() else {
            return Vec::new();
        };
        guard
            .history
            .items
            .iter()
            .filter(|i| i.is_antigravity())
            .cloned()
            .collect()
    }

    fn layout_header(&mut self, width: f32) {
        self.header_hits.clear();

        // Fixed collapse/expand button in Band 1 (0px displacement between expanded & collapsed)
        let toggle_r = RectF::new(width - 36.0, 25.0, width - 10.0, 49.0);
        self.header_hits.push(HeaderBtnHit {
            btn: HeaderBtn::Collapse,
            rect: toggle_r,
        });

        if self.collapsed {
            return;
        }

        // Band 2 recessed toolbar buttons
        let top = 64.0;
        let btn_h = 24.0;
        let mut x = 12.0;

        let auto_jump_r = RectF::new(x, top, x + 68.0, top + btn_h);
        x = auto_jump_r.r + 6.0;
        self.header_hits.push(HeaderBtnHit {
            btn: HeaderBtn::AutoJump,
            rect: auto_jump_r,
        });

        let pin_r = RectF::new(x, top, x + 30.0, top + btn_h);
        x = pin_r.r + 6.0;
        self.header_hits.push(HeaderBtnHit {
            btn: HeaderBtn::Pin,
            rect: pin_r,
        });

        let clear_r = RectF::new(x, top, x + 44.0, top + btn_h);
        self.header_hits.push(HeaderBtnHit {
            btn: HeaderBtn::Clear,
            rect: clear_r,
        });
    }

    fn make_layout(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        max_w: f32,
        max_h: f32,
    ) -> Option<(IDWriteTextLayout, f32)> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout = unsafe {
            self.dwrite_factory
                .CreateTextLayout(&wide, fmt, max_w.max(10.0), max_h.max(10.0))
                .ok()?
        };
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = layout.GetMetrics(&mut metrics);
        }
        Some((layout, metrics.height))
    }

    fn paint(&mut self) {
        self.ensure_render_target();
        let (w_px, h_px) = self.client_px();
        let width = self.px_to_dip(w_px as f32);
        let height = self.px_to_dip(h_px as f32);

        self.layout_header(width);
        let items = self.visible_items();
        let unread_count = items.iter().filter(|i| !i.read).count();
        let has_unread_approval = items
            .iter()
            .any(|i| !i.read && i.kind == NotifKind::Approval);
        let has_unread_any = unread_count > 0;

        let card_x = CARD_PAD_X;
        let card_w = (width - CARD_PAD_X * 2.0).max(120.0);
        let text_w = (card_w - 23.0).max(80.0);
        let list_top = HEADER_H + if self.toast_text.is_some() { 22.0 } else { 0.0 };
        let list_bottom = (height - FOOTER_H).max(list_top + 10.0);
        let list_h = (list_bottom - list_top).max(10.0);

        struct BuiltCard {
            item: NotifItem,
            top_y: f32,
            height: f32,
            title_layout: Option<IDWriteTextLayout>,
            title_h: f32,
            body_layout: Option<IDWriteTextLayout>,
        }

        let mut built_cards = Vec::with_capacity(items.len());
        let mut y_cursor = LIST_PAD_TOP;
        for item in &items {
            let (title_layout, raw_title_h) = self
                .make_layout(&item.title, &self.fmt_title, text_w, 36.0)
                .map(|(l, h)| (Some(l), h))
                .unwrap_or((None, 17.0));
            let title_h = raw_title_h.clamp(16.0, 36.0);

            let body_fmt = if item.kind == NotifKind::Approval {
                &self.fmt_mono_body
            } else {
                &self.fmt_body
            };
            let (body_layout, raw_body_h) = if item.body.is_empty() {
                (None, 0.0)
            } else {
                self.make_layout(&item.body, body_fmt, text_w, 48.0)
                    .map(|(l, h)| (Some(l), h))
                    .unwrap_or((None, 0.0))
            };
            let body_h = if body_layout.is_some() {
                raw_body_h.clamp(15.0, 48.0)
            } else {
                0.0
            };

            let card_h =
                (32.0 + title_h + if body_h > 0.0 { 4.0 + body_h } else { 0.0 } + 28.0)
                    .clamp(88.0, 166.0);
            built_cards.push(BuiltCard {
                item: item.clone(),
                top_y: y_cursor,
                height: card_h,
                title_layout,
                title_h,
                body_layout,
            });
            y_cursor += card_h + CARD_GAP;
        }

        let content_h = if built_cards.is_empty() {
            0.0
        } else {
            y_cursor - CARD_GAP + LIST_PAD_BOTTOM
        };
        self.max_scroll_y = (content_h - list_h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll_y);

        let now_secs = Utc::now().timestamp();
        let mut new_card_hits = Vec::with_capacity(built_cards.len());

        let Some(rt) = self.render_target.clone() else {
            return;
        };

        let hr = unsafe {
            rt.BeginDraw();
            // Canvas: #E9EBE7 light tactical paper
            rt.Clear(Some(&color_hex(0xE9EBE7, 1.0)));

            let brush: ID2D1SolidColorBrush =
                match rt.CreateSolidColorBrush(&color_hex(0x171A1D, 1.0), None) {
                    Ok(b) => b,
                    Err(_) => {
                        let _ = rt.EndDraw(None, None);
                        return;
                    }
                };

            let (sem_accent, sem_code_light, sem_dark_text, sem_kicker_text, sem_kicker_color, sem_paper_collapsed, sem_collapsed_zh) =
                if has_unread_approval {
                    (
                        0xEAB308u32,
                        0x8A6500u32,
                        0xFFD802u32,
                        "CAUTION",
                        0xFFD802u32,
                        0xFFFBEBu32,
                        "待审批 · 待处理",
                    )
                } else if has_unread_any {
                    (
                        0x0098DCu32,
                        0x0075A8u32,
                        0x4AABEAu32,
                        "UNREAD",
                        0x4AABEAu32,
                        0xF3F4EFu32,
                        "新完成 · 未读通知",
                    )
                } else {
                    (
                        0x9CA3AFu32,
                        0x6B7280u32,
                        0xD1D5DBu32,
                        "STANDBY",
                        0x9CA3AFu32,
                        0xF3F4EFu32,
                        "待机中 · ALL READ",
                    )
                };

            // Band 1: Status header (0..BAND1_H) — identical coordinates in expanded & collapsed states
            let band1_bg = if self.collapsed {
                sem_paper_collapsed
            } else {
                0xF3F4EF
            };
            brush.SetColor(&color_hex(band1_bg, 1.0));
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: width,
                    bottom: BAND1_H,
                },
                &brush,
            );

            // Detail A: 4px semantic signal bar strictly inside Band 1 (stops cleanly at divider, does not enter Band 2)
            brush.SetColor(&color_hex(sem_accent, 1.0));
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: 4.0,
                    bottom: BAND1_H,
                },
                &brush,
            );

            // Right slanted graphite counter bay (#242A31)
            let bay_top_x = (width - 90.0).max(120.0);
            let bay_bot_x = (width - 100.0).max(110.0);
            brush.SetColor(&color_hex(0x242A31, 1.0));
            fill_polygon(
                &self.d2d_factory,
                &rt,
                &brush,
                &[
                    D2D_POINT_2F { x: bay_top_x, y: 0.0 },
                    D2D_POINT_2F { x: width, y: 0.0 },
                    D2D_POINT_2F { x: width, y: BAND1_H },
                    D2D_POINT_2F { x: bay_bot_x, y: BAND1_H },
                ],
            );

            // Subtle 1.5px semantic accent bevel along the slanted left edge
            brush.SetColor(&color_hex(sem_accent, 0.50));
            fill_polygon(
                &self.d2d_factory,
                &rt,
                &brush,
                &[
                    D2D_POINT_2F { x: bay_top_x, y: 0.0 },
                    D2D_POINT_2F { x: bay_top_x + 1.5, y: 0.0 },
                    D2D_POINT_2F { x: bay_bot_x + 1.5, y: BAND1_H },
                    D2D_POINT_2F { x: bay_bot_x, y: BAND1_H },
                ],
            );

            // Counter number & monospace status kicker inside graphite bay
            let bay_count_str = format!("{:02}", unread_count.min(99));
            let bay_count_w: Vec<u16> = bay_count_str.encode_utf16().collect();
            brush.SetColor(&color_hex(sem_dark_text, 1.0));
            rt.DrawText(
                &bay_count_w,
                &self.fmt_bay_count,
                &D2D_RECT_F {
                    left: bay_top_x,
                    top: 10.0,
                    right: (width - 40.0).max(bay_top_x + 10.0),
                    bottom: 34.0,
                },
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            let bay_kicker_w: Vec<u16> = sem_kicker_text.encode_utf16().collect();
            brush.SetColor(&color_hex(sem_kicker_color, 1.0));
            rt.DrawText(
                &bay_kicker_w,
                &self.fmt_bay_kicker,
                &D2D_RECT_F {
                    left: bay_top_x,
                    top: 35.0,
                    right: (width - 40.0).max(bay_top_x + 10.0),
                    bottom: 49.0,
                },
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );

            // Top-right 24x24 '/' yellow/black hazard corner (fixed)
            draw_hazard_corner(&self.d2d_factory, &rt, &brush, width, 24.0);

            // Row 1 left: 6x6 status dot + PRTS // NOTIF
            brush.SetColor(&color_hex(sem_accent, 1.0));
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 14.0,
                    top: 14.5,
                    right: 20.0,
                    bottom: 20.5,
                },
                &brush,
            );
            let kicker_w: Vec<u16> = "PRTS // NOTIF".encode_utf16().collect();
            brush.SetColor(&color_hex(
                if self.collapsed {
                    sem_code_light
                } else {
                    0x5B636B
                },
                1.0,
            ));
            rt.DrawText(
                &kicker_w,
                &self.fmt_mono_kicker,
                &D2D_RECT_F {
                    left: 25.0,
                    top: 11.0,
                    right: (bay_bot_x - 4.0).max(40.0),
                    bottom: 24.0,
                },
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );

            // Row 2 left: expanded title vs collapsed status text
            if self.collapsed {
                let st_w: Vec<u16> = sem_collapsed_zh.encode_utf16().collect();
                brush.SetColor(&color_hex(0x171A1D, 1.0));
                rt.DrawText(
                    &st_w,
                    &self.fmt_collapsed_status,
                    &D2D_RECT_F {
                        left: 14.0,
                        top: 28.0,
                        right: (bay_bot_x - 4.0).max(40.0),
                        bottom: 49.0,
                    },
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            } else {
                let title_w: Vec<u16> = "反重力通知".encode_utf16().collect();
                brush.SetColor(&color_hex(0x171A1D, 1.0));
                rt.DrawText(
                    &title_w,
                    &self.fmt_header_title,
                    &D2D_RECT_F {
                        left: 14.0,
                        top: 25.0,
                        right: (bay_bot_x - 4.0).max(40.0),
                        bottom: 48.0,
                    },
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                brush.SetColor(&color_hex(0x0098DC, 1.0));
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: 14.0,
                        top: 49.5,
                        right: 50.0,
                        bottom: 52.0,
                    },
                    &brush,
                );
            }

            // Fixed Collapse/Expand button in Band 1 (width-36..width-10, 25..49)
            if let Some(toggle_hit) = self
                .header_hits
                .iter()
                .find(|h| h.btn == HeaderBtn::Collapse)
            {
                let hovered =
                    self.hover_inside && toggle_hit.rect.contains(self.hover_x, self.hover_y);
                let (bg, border, fg) = if hovered {
                    (0x00587Eu32, 0x0098DCu32, 0xFFFFFFu32)
                } else {
                    (0x2F363Eu32, 0x4B5563u32, 0xF3F4EFu32)
                };
                if let Some(fill_geo) =
                    create_chamfer_rect_inset(&self.d2d_factory, &toggle_hit.rect, 5.0, 0.0)
                {
                    brush.SetColor(&color_hex(bg, 1.0));
                    rt.FillGeometry(&fill_geo, &brush, None);
                }
                if let Some(stroke_geo) =
                    create_chamfer_rect_inset(&self.d2d_factory, &toggle_hit.rect, 5.0, 0.5)
                {
                    brush.SetColor(&color_hex(border, 1.0));
                    rt.DrawGeometry(&stroke_geo, &brush, 1.0, None);
                }
                let cx = (toggle_hit.rect.l + toggle_hit.rect.r) * 0.5;
                let cy = (toggle_hit.rect.t + toggle_hit.rect.b) * 0.5;
                brush.SetColor(&color_hex(fg, 1.0));
                if self.collapsed {
                    // Crisp diagonal expand arrows (⤢)
                    rt.DrawLine(
                        D2D_POINT_2F { x: cx + 1.2, y: cy - 1.2 },
                        D2D_POINT_2F { x: cx + 4.5, y: cy - 4.5 },
                        &brush,
                        1.4,
                        None,
                    );
                    rt.DrawLine(
                        D2D_POINT_2F { x: cx + 1.8, y: cy - 4.5 },
                        D2D_POINT_2F { x: cx + 4.5, y: cy - 4.5 },
                        &brush,
                        1.4,
                        None,
                    );
                    rt.DrawLine(
                        D2D_POINT_2F { x: cx + 4.5, y: cy - 4.5 },
                        D2D_POINT_2F { x: cx + 4.5, y: cy - 1.8 },
                        &brush,
                        1.4,
                        None,
                    );
                    rt.DrawLine(
                        D2D_POINT_2F { x: cx - 1.2, y: cy + 1.2 },
                        D2D_POINT_2F { x: cx - 4.5, y: cy + 4.5 },
                        &brush,
                        1.4,
                        None,
                    );
                    rt.DrawLine(
                        D2D_POINT_2F { x: cx - 4.5, y: cy + 1.8 },
                        D2D_POINT_2F { x: cx - 4.5, y: cy + 4.5 },
                        &brush,
                        1.4,
                        None,
                    );
                    rt.DrawLine(
                        D2D_POINT_2F { x: cx - 4.5, y: cy + 4.5 },
                        D2D_POINT_2F { x: cx - 1.8, y: cy + 4.5 },
                        &brush,
                        1.4,
                        None,
                    );
                } else {
                    // Crisp horizontal minimize dash (—)
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: cx - 4.0,
                            top: cy - 0.8,
                            right: cx + 4.0,
                            bottom: cy + 0.8,
                        },
                        &brush,
                    );
                }
            }

            if self.collapsed {
                // Collapsed bottom semantic accent edge (matches the 4px top-left bar)
                brush.SetColor(&color_hex(sem_accent, 1.0));
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: 0.0,
                        top: height - FOOTER_BAR_H,
                        right: width,
                        bottom: height,
                    },
                    &brush,
                );
                // Crisp 1-physical-pixel segmented outer frame (does not overwrite accent bars or hazard corner)
                draw_window_frame(&rt, &brush, width, height, bay_top_x, self.eff_dpi, true);
                self.card_hits.clear();
                let res = rt.EndDraw(None, None);
                if res.is_err() {
                    self.render_target = None;
                    self.request_repaint();
                }
                return;
            }

            // Band 1 bottom divider
            brush.SetColor(&color_hex(0xC5CAC5, 1.0));
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: BAND1_H - 1.0,
                    right: width,
                    bottom: BAND1_H,
                },
                &brush,
            );

            // Subtle 24px technical grid across canvas
            brush.SetColor(&color_hex(0x171A1D, 0.032));
            let mut gx = 24.0;
            while gx < width {
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: gx,
                        top: HEADER_H,
                        right: gx + 1.0,
                        bottom: height - FOOTER_H,
                    },
                    &brush,
                );
                gx += 24.0;
            }
            let mut gy = HEADER_H + 24.0;
            while gy < height - FOOTER_H {
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: 0.0,
                        top: gy,
                        right: width,
                        bottom: gy + 1.0,
                    },
                    &brush,
                );
                gy += 24.0;
            }

            // Band 2: Clean recessed toolbar strip (BAND1_H..HEADER_H), NO left semantic bar
            brush.SetColor(&color_hex(0xE4E7E1, 1.0));
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: BAND1_H,
                    right: width,
                    bottom: HEADER_H,
                },
                &brush,
            );
            brush.SetColor(&color_hex(0xC5CAC5, 1.0));
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: HEADER_H - 1.0,
                    right: width,
                    bottom: HEADER_H,
                },
                &brush,
            );

            // Band 2: Sharp chamfered toolbar buttons (AutoJump, Pin, Clear)
            for hit in &self.header_hits {
                if hit.btn == HeaderBtn::Collapse {
                    continue;
                }
                let hovered = self.hover_inside && hit.rect.contains(self.hover_x, self.hover_y);
                let active = match hit.btn {
                    HeaderBtn::Pin => self.config.topmost,
                    HeaderBtn::AutoJump => self.config.auto_jump_conversation,
                    _ => false,
                };
                let (bg, border, fg, bar_color, label) = match hit.btn {
                    HeaderBtn::AutoJump => (
                        if active {
                            if hovered {
                                0xD5ECFA
                            } else {
                                0xE6F4FC
                            }
                        } else if hovered {
                            0xD8DCD6
                        } else {
                            0xE9ECE6
                        },
                        if active { 0x55B9E8 } else { 0xAEB4AF },
                        if active { 0x006896 } else { 0x374151 },
                        if active { Some(0x0098DC) } else { None },
                        "自动跳转",
                    ),
                    HeaderBtn::Pin => (
                        if active {
                            if hovered {
                                0xF9ECB3
                            } else {
                                0xFDF6D3
                            }
                        } else if hovered {
                            0xD8DCD6
                        } else {
                            0xE9ECE6
                        },
                        if active { 0xD9B650 } else { 0xAEB4AF },
                        if active { 0x7A6200 } else { 0x374151 },
                        if active { Some(0xEAB308) } else { None },
                        "顶",
                    ),
                    HeaderBtn::Clear => (
                        if hovered { 0xFEE2E2 } else { 0xE9ECE6 },
                        if hovered { 0xDC2626 } else { 0xAEB4AF },
                        if hovered { 0xB91C1C } else { 0x374151 },
                        None,
                        "清空",
                    ),
                    HeaderBtn::Collapse => unreachable!(),
                };

                if let Some(fill_geo) = create_chamfer_rect_inset(&self.d2d_factory, &hit.rect, 5.0, 0.0) {
                    brush.SetColor(&color_hex(bg, 1.0));
                    rt.FillGeometry(&fill_geo, &brush, None);
                }
                if let Some(stroke_geo) = create_chamfer_rect_inset(&self.d2d_factory, &hit.rect, 5.0, 0.5) {
                    brush.SetColor(&color_hex(border, 1.0));
                    rt.DrawGeometry(&stroke_geo, &brush, 1.0, None);
                }
                if let Some(bc) = bar_color {
                    brush.SetColor(&color_hex(bc, 1.0));
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: hit.rect.l,
                            top: hit.rect.t,
                            right: hit.rect.l + 3.0,
                            bottom: hit.rect.b,
                        },
                        &brush,
                    );
                }
                let lbl_left = if bar_color.is_some() {
                    hit.rect.l + 3.0
                } else {
                    hit.rect.l
                };
                let lbl_w: Vec<u16> = label.encode_utf16().collect();
                brush.SetColor(&color_hex(fg, 1.0));
                rt.DrawText(
                    &lbl_w,
                    &self.fmt_btn,
                    &D2D_RECT_F {
                        left: lbl_left,
                        top: hit.rect.t,
                        right: hit.rect.r,
                        bottom: hit.rect.b,
                    },
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Optional copy toast bar
            if let Some(toast) = &self.toast_text {
                brush.SetColor(&color_hex(0xE6F4EA, 1.0));
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: 0.0,
                        top: HEADER_H,
                        right: width,
                        bottom: HEADER_H + 22.0,
                    },
                    &brush,
                );
                brush.SetColor(&color_hex(0xB7DFC0, 1.0));
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: 0.0,
                        top: HEADER_H + 21.0,
                        right: width,
                        bottom: HEADER_H + 22.0,
                    },
                    &brush,
                );
                let tw: Vec<u16> = toast.encode_utf16().collect();
                brush.SetColor(&color_hex(0x15803D, 1.0));
                rt.DrawText(
                    &tw,
                    &self.fmt_btn,
                    &D2D_RECT_F {
                        left: 8.0,
                        top: HEADER_H,
                        right: width - 8.0,
                        bottom: HEADER_H + 22.0,
                    },
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Scrollable card list clip region
            let clip_rect = D2D_RECT_F {
                left: 1.0,
                top: list_top,
                right: width - 1.0,
                bottom: list_bottom,
            };
            rt.PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            if built_cards.is_empty() {
                let cy = list_top + list_h * 0.42;
                let e1: Vec<u16> = "暂无未处理通知".encode_utf16().collect();
                let e2: Vec<u16> = "新通知到达时会自动停留在副屏".encode_utf16().collect();
                brush.SetColor(&color_hex(0x4B5563, 1.0));
                rt.DrawText(
                    &e1,
                    &self.fmt_empty_title,
                    &D2D_RECT_F {
                        left: 16.0,
                        top: cy - 18.0,
                        right: width - 16.0,
                        bottom: cy + 8.0,
                    },
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                brush.SetColor(&color_hex(0x7D8794, 1.0));
                rt.DrawText(
                    &e2,
                    &self.fmt_empty_sub,
                    &D2D_RECT_F {
                        left: 16.0,
                        top: cy + 12.0,
                        right: width - 16.0,
                        bottom: cy + 36.0,
                    },
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            } else {
                for card in &built_cards {
                    let top = list_top + card.top_y - self.scroll_y;
                    let bottom = top + card.height;
                    if bottom < list_top || top > list_bottom {
                        continue;
                    }
                    let rect = RectF::new(card_x, top, card_x + card_w, bottom);
                    let dismiss_rect =
                        RectF::new(rect.r - 23.0, rect.t + 5.0, rect.r - 7.0, rect.t + 22.0);
                    let toggle_read_rect =
                        RectF::new(rect.r - 70.0, rect.b - 19.5, rect.r - 8.0, rect.b - 3.5);
                    let card_hover = self.hover_inside && rect.contains(self.hover_x, self.hover_y);
                    let dismiss_hover =
                        self.hover_inside && dismiss_rect.contains(self.hover_x, self.hover_y);

                    let (bg, border, accent, code_color, title_color, body_color, div_alpha, code_text) =
                        if card.item.read {
                            let label = match card.item.kind {
                                NotifKind::Approval => "READ // 待审批".to_string(),
                                NotifKind::Finished => "READ // 已完成".to_string(),
                                NotifKind::Other => format!("READ // {}", card.item.badge),
                            };
                            (
                                if card_hover { 0xE4E7E1 } else { 0xECEEE9 },
                                0xD2D6D0,
                                0xAEB4AF,
                                0x8C959F,
                                0x6E7781,
                                0x8C959F,
                                0.09,
                                label,
                            )
                        } else {
                            match card.item.kind {
                                NotifKind::Approval => (
                                    if card_hover { 0xFEF3C7 } else { 0xFFFBEB },
                                    0xD9B650,
                                    0xEAB308,
                                    0x8A6500,
                                    0x171A1D,
                                    0x374151,
                                    0.14,
                                    "CAUTION // 待审批".to_string(),
                                ),
                                NotifKind::Finished => (
                                    if card_hover { 0xF0F7FC } else { 0xFFFFFF },
                                    0xC0C6C0,
                                    0x0098DC,
                                    0x0075A8,
                                    0x171A1D,
                                    0x525B65,
                                    0.14,
                                    "RI // 已完成".to_string(),
                                ),
                                NotifKind::Other => (
                                    if card_hover { 0xF1F3F0 } else { 0xFFFFFF },
                                    0xC0C6C0,
                                    0x64748B,
                                    0x475569,
                                    0x171A1D,
                                    0x525B65,
                                    0.14,
                                    format!("{} // INFO", card.item.badge),
                                ),
                            }
                        };

                    // Subtle 1px drop shadow directly under card
                    brush.SetColor(&color_hex(0x171A1D, 0.08));
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: rect.l + 1.0,
                            top: rect.b,
                            right: rect.r,
                            bottom: rect.b + 1.0,
                        },
                        &brush,
                    );

                    // Card chamfered background + pixel-crisp 0.5-inset border
                    if let Some(fill_geo) = create_chamfer_rect_inset(&self.d2d_factory, &rect, 12.0, 0.0) {
                        brush.SetColor(&color_hex(bg, 1.0));
                        rt.FillGeometry(&fill_geo, &brush, None);
                    }
                    if let Some(stroke_geo) = create_chamfer_rect_inset(&self.d2d_factory, &rect, 12.0, 0.5) {
                        brush.SetColor(&color_hex(border, 1.0));
                        rt.DrawGeometry(&stroke_geo, &brush, 1.0, None);
                    }

                    // 5px solid left signal bar
                    brush.SetColor(&color_hex(accent, 1.0));
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: rect.l,
                            top: rect.t,
                            right: rect.l + 5.0,
                            bottom: rect.b,
                        },
                        &brush,
                    );

                    // Top row: pure 3-part layout (monospace code + relative timestamp + close '×')
                    let time_right = dismiss_rect.l - 3.0;
                    let time_left = (rect.r - 82.0).max(rect.l + 94.0);
                    let code_right = (rect.r - 78.0).max(rect.l + 60.0);

                    let code_w: Vec<u16> = code_text.encode_utf16().collect();
                    brush.SetColor(&color_hex(code_color, 1.0));
                    rt.DrawText(
                        &code_w,
                        &self.fmt_mono_code,
                        &D2D_RECT_F {
                            left: rect.l + 12.0,
                            top: rect.t + 7.0,
                            right: code_right,
                            bottom: rect.t + 23.0,
                        },
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );

                    let rel = format_relative_time(card.item.arrival_unix_secs, now_secs);
                    let rel_w: Vec<u16> = rel.encode_utf16().collect();
                    brush.SetColor(&color_hex(
                        if card.item.read { 0x8C959F } else { 0x5F6873 },
                        1.0,
                    ));
                    rt.DrawText(
                        &rel_w,
                        &self.fmt_time,
                        &D2D_RECT_F {
                            left: time_left,
                            top: rect.t + 7.0,
                            right: time_right,
                            bottom: rect.t + 23.0,
                        },
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );

                    if dismiss_hover {
                        brush.SetColor(&color_hex(0xFEE2E2, 1.0));
                        rt.FillRectangle(&dismiss_rect.to_d2d(), &brush);
                    }
                    let x_w: Vec<u16> = "×".encode_utf16().collect();
                    brush.SetColor(&color_hex(
                        if dismiss_hover { 0xB91C1C } else { 0x6B7280 },
                        1.0,
                    ));
                    rt.DrawText(
                        &x_w,
                        &self.fmt_close,
                        &dismiss_rect.to_d2d(),
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );

                    // Hairline divider
                    brush.SetColor(&color_hex(0x171A1D, div_alpha));
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: rect.l + 12.0,
                            top: rect.t + 27.0,
                            right: rect.r - 9.0,
                            bottom: rect.t + 28.0,
                        },
                        &brush,
                    );

                    // Title
                    let title_y = rect.t + 32.0;
                    if let Some(tl) = &card.title_layout {
                        brush.SetColor(&color_hex(title_color, 1.0));
                        rt.DrawTextLayout(
                            D2D_POINT_2F {
                                x: rect.l + 12.0,
                                y: title_y,
                            },
                            tl,
                            &brush,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                    }

                    // Body
                    if let Some(bl) = &card.body_layout {
                        brush.SetColor(&color_hex(body_color, 1.0));
                        rt.DrawTextLayout(
                            D2D_POINT_2F {
                                x: rect.l + 12.0,
                                y: title_y + card.title_h + 4.0,
                            },
                            bl,
                            &brush,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                    }

                    // PRTS archive footer: hairline + micro ruler ticks + LOG + frameless [ ✓ 已读 ] / [ ↺ 未读 ]
                    brush.SetColor(&color_hex(
                        0x171A1D,
                        if card.item.read { 0.06 } else { 0.08 },
                    ));
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: rect.l + 12.0,
                            top: rect.b - 22.0,
                            right: rect.r - 9.0,
                            bottom: rect.b - 21.0,
                        },
                        &brush,
                    );

                    brush.SetColor(&color_hex(0x4B5563, 0.38));
                    let tick_base_y = rect.b - 9.0;
                    for &(tx, th) in &[(12.0f32, 5.0f32), (16.0, 3.0), (20.0, 3.0), (24.0, 5.0)] {
                        rt.FillRectangle(
                            &D2D_RECT_F {
                                left: rect.l + tx,
                                top: tick_base_y - th,
                                right: rect.l + tx + 1.0,
                                bottom: tick_base_y,
                            },
                            &brush,
                        );
                    }

                    let log_w: Vec<u16> = "LOG".encode_utf16().collect();
                    brush.SetColor(&color_hex(0x9CA3AF, 1.0));
                    rt.DrawText(
                        &log_w,
                        &self.fmt_card_log,
                        &D2D_RECT_F {
                            left: rect.l + 30.0,
                            top: rect.b - 20.0,
                            right: rect.l + 72.0,
                            bottom: rect.b - 3.0,
                        },
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );

                    let toggle_hover =
                        self.hover_inside && toggle_read_rect.contains(self.hover_x, self.hover_y);
                    if toggle_hover {
                        brush.SetColor(&color_hex(0x242A31, 1.0));
                        rt.FillRectangle(&toggle_read_rect.to_d2d(), &brush);
                    }
                    let cmd_fg = if toggle_hover {
                        if !card.item.read && card.item.kind == NotifKind::Approval {
                            0xFFD802u32
                        } else {
                            0x4AABEAu32
                        }
                    } else if !card.item.read && card.item.kind == NotifKind::Approval {
                        0x8F7A33u32
                    } else {
                        0x7D8794u32
                    };
                    brush.SetColor(&color_hex(cmd_fg, 1.0));
                    let open_b: Vec<u16> = "[".encode_utf16().collect();
                    rt.DrawText(
                        &open_b,
                        &self.fmt_card_bracket,
                        &D2D_RECT_F {
                            left: toggle_read_rect.l + 2.0,
                            top: toggle_read_rect.t,
                            right: toggle_read_rect.l + 10.0,
                            bottom: toggle_read_rect.b,
                        },
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );

                    let ix = toggle_read_rect.l + 15.0;
                    let iy = (toggle_read_rect.t + toggle_read_rect.b) * 0.5;
                    if card.item.read {
                        // Crisp minimalist undo arrow (↺)
                        rt.DrawLine(
                            D2D_POINT_2F { x: ix - 1.2, y: iy - 3.0 },
                            D2D_POINT_2F { x: ix - 3.3, y: iy - 0.9 },
                            &brush,
                            1.15,
                            None,
                        );
                        rt.DrawLine(
                            D2D_POINT_2F { x: ix - 3.3, y: iy - 0.9 },
                            D2D_POINT_2F { x: ix - 1.2, y: iy + 1.2 },
                            &brush,
                            1.15,
                            None,
                        );
                        rt.DrawLine(
                            D2D_POINT_2F { x: ix - 3.0, y: iy - 0.9 },
                            D2D_POINT_2F { x: ix + 2.3, y: iy - 0.9 },
                            &brush,
                            1.15,
                            None,
                        );
                        rt.DrawLine(
                            D2D_POINT_2F { x: ix + 2.3, y: iy - 0.9 },
                            D2D_POINT_2F { x: ix + 2.3, y: iy + 2.4 },
                            &brush,
                            1.15,
                            None,
                        );
                        rt.DrawLine(
                            D2D_POINT_2F { x: ix + 2.3, y: iy + 2.4 },
                            D2D_POINT_2F { x: ix - 0.8, y: iy + 2.4 },
                            &brush,
                            1.15,
                            None,
                        );
                    } else {
                        // Crisp minimalist check mark (✓)
                        rt.DrawLine(
                            D2D_POINT_2F { x: ix - 3.2, y: iy + 0.1 },
                            D2D_POINT_2F { x: ix - 0.9, y: iy + 2.5 },
                            &brush,
                            1.3,
                            None,
                        );
                        rt.DrawLine(
                            D2D_POINT_2F { x: ix - 0.9, y: iy + 2.5 },
                            D2D_POINT_2F { x: ix + 3.2, y: iy - 2.3 },
                            &brush,
                            1.3,
                            None,
                        );
                    }

                    let cmd_label = if card.item.read { "未读" } else { "已读" };
                    let cmd_w: Vec<u16> = cmd_label.encode_utf16().collect();
                    rt.DrawText(
                        &cmd_w,
                        &self.fmt_unread,
                        &D2D_RECT_F {
                            left: toggle_read_rect.l + 21.0,
                            top: toggle_read_rect.t,
                            right: toggle_read_rect.r - 10.0,
                            bottom: toggle_read_rect.b,
                        },
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );

                    let close_b: Vec<u16> = "]".encode_utf16().collect();
                    rt.DrawText(
                        &close_b,
                        &self.fmt_card_bracket,
                        &D2D_RECT_F {
                            left: toggle_read_rect.r - 10.0,
                            top: toggle_read_rect.t,
                            right: toggle_read_rect.r - 2.0,
                            bottom: toggle_read_rect.b,
                        },
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );

                    let copy_text = if card.item.body.is_empty() {
                        card.item.title.clone()
                    } else {
                        format!("{}\n{}", card.item.title, card.item.body)
                    };
                    new_card_hits.push(CardHit {
                        key: card.item.key.clone(),
                        kind: card.item.kind,
                        body: card.item.body.clone(),
                        arrival_unix_secs: card.item.arrival_unix_secs,
                        conversation_hint: card.item.conversation_hint.clone(),
                        copy_text,
                        rect,
                        dismiss_rect,
                        toggle_read_rect,
                    });
                }
            }

            // Thin scrollbar
            if self.max_scroll_y > 1.0 {
                let track_h = (list_h - 8.0).max(20.0);
                let thumb_h = (track_h * (list_h / content_h)).clamp(24.0, track_h);
                let ratio = self.scroll_y / self.max_scroll_y;
                let thumb_top = list_top + 4.0 + ratio * (track_h - thumb_h);
                brush.SetColor(&color_hex(0x171A1D, 0.28));
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: width - 5.0,
                        top: thumb_top,
                        right: width - 2.0,
                        bottom: thumb_top + thumb_h,
                    },
                    &brush,
                );
            }

            rt.PopAxisAlignedClip();

            // Footer bar
            let footer_top = height - FOOTER_H;
            brush.SetColor(&color_hex(0xE1E4DF, 1.0));
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: footer_top,
                    right: width,
                    bottom: height - FOOTER_BAR_H,
                },
                &brush,
            );
            brush.SetColor(&color_hex(0xC5CAC5, 1.0));
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: footer_top,
                    right: width,
                    bottom: footer_top + 1.0,
                },
                &brush,
            );
            // Ruler ticks
            brush.SetColor(&color_hex(0x171A1D, 0.22));
            let mut tx = 14.0;
            while tx < width - 6.0 {
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: tx,
                        top: footer_top + 1.0,
                        right: tx + 1.0,
                        bottom: footer_top + 5.0,
                    },
                    &brush,
                );
                tx += 14.0;
            }
            let fl_w: Vec<u16> = "WPN // LIVE".encode_utf16().collect();
            brush.SetColor(&color_hex(0x5B636B, 1.0));
            rt.DrawText(
                &fl_w,
                &self.fmt_footer,
                &D2D_RECT_F {
                    left: 12.0,
                    top: footer_top + 4.0,
                    right: width * 0.6,
                    bottom: height - FOOTER_BAR_H - 1.0,
                },
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            let fr_w: Vec<u16> = "SYNC OK".encode_utf16().collect();
            brush.SetColor(&color_hex(0x15803D, 1.0));
            rt.DrawText(
                &fr_w,
                &self.fmt_footer_bold,
                &D2D_RECT_F {
                    left: width * 0.5,
                    top: footer_top + 4.0,
                    right: width - 12.0,
                    bottom: height - FOOTER_BAR_H - 1.0,
                },
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );

            // Bottom semantic accent edge (matches the 4px truncated top-left bar)
            brush.SetColor(&color_hex(sem_accent, 1.0));
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: height - FOOTER_BAR_H,
                    right: width,
                    bottom: height,
                },
                &brush,
            );

            // Crisp 1-physical-pixel segmented outer frame (does not overwrite accent bars or hazard corner)
            draw_window_frame(&rt, &brush, width, height, bay_top_x, self.eff_dpi, false);

            rt.EndDraw(None, None)
        };

        self.card_hits = new_card_hits;

        if hr.is_err() {
            self.render_target = None;
            self.request_repaint();
        }
    }

    fn handle_header_click(&mut self, btn: HeaderBtn) {
        match btn {
            HeaderBtn::AutoJump => {
                self.config.auto_jump_conversation = !self.config.auto_jump_conversation;
                save_config(&self.config);
                self.request_repaint();
            }
            HeaderBtn::Pin => {
                self.config.topmost = !self.config.topmost;
                save_config(&self.config);
                self.apply_topmost();
                self.request_repaint();
            }
            HeaderBtn::Clear => {
                if let Ok(mut guard) = self.shared.lock() {
                    if guard.history.clear_visible() {
                        save_history(&guard.history);
                    }
                }
                self.scroll_y = 0.0;
                self.sync_known_visible_keys();
                self.request_repaint();
            }
            HeaderBtn::Collapse => {
                if self.collapsed {
                    self.expand();
                } else {
                    self.collapse();
                }
            }
        }
    }

    fn show_tray_menu(&mut self) {
        unsafe {
            let Ok(hmenu) = CreatePopupMenu() else {
                return;
            };
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_TOGGLE_VISIBLE, w!("显示 / 隐藏"));
            let collapse_label = if self.collapsed {
                w!("展开侧边栏")
            } else {
                w!("收起为状态条")
            };
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_TOGGLE_COLLAPSE, collapse_label);
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_DOCK_SECONDARY, w!("停靠到副屏右侧"));
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let pin_flags = MF_STRING
                | if self.config.topmost {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
            let _ = AppendMenuW(hmenu, pin_flags, CMD_TOGGLE_TOPMOST, w!("窗口置顶"));
            let jump_flags = MF_STRING
                | if self.config.auto_jump_conversation {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
            let _ = AppendMenuW(
                hmenu,
                jump_flags,
                CMD_TOGGLE_AUTO_JUMP,
                w!("点击自动跳转对话 (Ctrl+K)"),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_MARK_ALL_READ, w!("全部标为已读"));
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_REFRESH_NOW, w!("立即刷新"));
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_CLEAR_ALL, w!("清空当前通知"));
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_QUIT, w!("退出"));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                hmenu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(hmenu);

            match cmd.0 as usize {
                CMD_TOGGLE_VISIBLE => self.toggle_visibility(),
                CMD_TOGGLE_COLLAPSE => self.handle_header_click(HeaderBtn::Collapse),
                CMD_DOCK_SECONDARY => self.dock_to_secondary_right(),
                CMD_TOGGLE_TOPMOST => self.handle_header_click(HeaderBtn::Pin),
                CMD_TOGGLE_AUTO_JUMP => self.handle_header_click(HeaderBtn::AutoJump),
                CMD_MARK_ALL_READ => {
                    if let Ok(mut guard) = self.shared.lock() {
                        if guard.history.mark_all_read() {
                            save_history(&guard.history);
                        }
                    }
                    self.request_repaint();
                }
                CMD_REFRESH_NOW => {
                    self.force_refresh.store(true, Ordering::Release);
                }
                CMD_CLEAR_ALL => self.handle_header_click(HeaderBtn::Clear),
                CMD_QUIT => {
                    self.save_window_rect();
                    let _ = DestroyWindow(self.hwnd);
                }
                _ => {}
            }
        }
    }

    fn toggle_visibility(&mut self) {
        unsafe {
            let visible = IsWindowVisible(self.hwnd).as_bool();
            if visible {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            } else {
                self.ensure_on_screen();
                let _ = ShowWindow(self.hwnd, SW_SHOW);
                self.request_repaint();
            }
        }
    }

    fn add_tray_icon(&self) {
        let mut tip = [0u16; 128];
        let text = "反重力通知侧边栏";
        for (i, u) in text.encode_utf16().take(127).enumerate() {
            tip[i] = u;
        }
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY_ICON,
            hIcon: self.tray_icon.unwrap_or_default(),
            szTip: tip,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }

    fn remove_tray_icon(&self) {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ID,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }
}

fn state_from_hwnd(hwnd: HWND) -> *mut AppState {
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(hwnd, GWLP_USERDATA)
            as *mut AppState
    }
}

fn detect_resize_edge_for_state(x: f32, y: f32, w: f32, h: f32, collapsed: bool) -> ResizeEdge {
    let on_left = x < RESIZE_BORDER;
    let on_right = x > w - RESIZE_BORDER;
    if collapsed {
        return if on_left {
            ResizeEdge::Left
        } else if on_right {
            ResizeEdge::Right
        } else {
            ResizeEdge::None
        };
    }

    let on_top = y < RESIZE_BORDER;
    let on_bottom = y > h - RESIZE_BORDER;

    if on_top && on_left {
        ResizeEdge::TopLeft
    } else if on_top && on_right {
        ResizeEdge::TopRight
    } else if on_bottom && on_left {
        ResizeEdge::BottomLeft
    } else if on_bottom && on_right {
        ResizeEdge::BottomRight
    } else if on_left {
        ResizeEdge::Left
    } else if on_right {
        ResizeEdge::Right
    } else if on_top {
        ResizeEdge::Top
    } else if on_bottom {
        ResizeEdge::Bottom
    } else {
        ResizeEdge::None
    }
}

fn hit_test(hwnd: HWND, state: &AppState, lparam: LPARAM) -> LRESULT {
    let sx = (lparam.0 & 0xFFFF) as i16 as i32;
    let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
    let mut pt = POINT { x: sx, y: sy };
    unsafe {
        let _ = ScreenToClient(hwnd, &mut pt);
    }
    let (w_px, h_px) = state.client_px();
    let w = state.px_to_dip(w_px as f32);
    let h = state.px_to_dip(h_px as f32);
    let x = state.px_to_dip(pt.x as f32);
    let y = state.px_to_dip(pt.y as f32);

    if detect_resize_edge_for_state(x, y, w, h, state.collapsed) != ResizeEdge::None {
        return LRESULT(HTCLIENT as isize);
    }

    if state.collapsed {
        if state.header_hits.iter().any(|h| h.rect.contains(x, y)) {
            return LRESULT(HTCLIENT as isize);
        }
        return LRESULT(HTCAPTION as isize);
    }

    if y <= HEADER_H {
        if state.header_hits.iter().any(|h| h.rect.contains(x, y)) {
            return LRESULT(HTCLIENT as isize);
        }
        return LRESULT(HTCAPTION as isize);
    }

    LRESULT(HTCLIENT as isize)
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = state_from_hwnd(hwnd);

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_NCHITTEST => {
            if !ptr.is_null() {
                return hit_test(hwnd, &*ptr, lparam);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCLBUTTONDBLCLK => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                if state.collapsed {
                    state.expand();
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SETCURSOR => {
            if !ptr.is_null() && (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                let state = &*ptr;
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = ScreenToClient(hwnd, &mut pt);
                let (w_px, h_px) = state.client_px();
                let edge = if state.resizing != ResizeEdge::None {
                    state.resizing
                } else {
                    detect_resize_edge_for_state(
                        state.px_to_dip(pt.x as f32),
                        state.px_to_dip(pt.y as f32),
                        state.px_to_dip(w_px as f32),
                        state.px_to_dip(h_px as f32),
                        state.collapsed,
                    )
                };
                let cursor_id = match edge {
                    ResizeEdge::Left | ResizeEdge::Right => IDC_SIZEWE,
                    ResizeEdge::Top | ResizeEdge::Bottom => IDC_SIZENS,
                    ResizeEdge::TopLeft | ResizeEdge::BottomRight => IDC_SIZENWSE,
                    ResizeEdge::TopRight | ResizeEdge::BottomLeft => IDC_SIZENESW,
                    ResizeEdge::None => IDC_ARROW,
                };
                if let Ok(cur) = LoadCursorW(None, cursor_id) {
                    let _ = SetCursor(cur);
                }
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SIZE => {
            if !ptr.is_null() {
                let w = (lparam.0 & 0xFFFF) as u32;
                let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
                (*ptr).resize_render_target(w, h);
                (*ptr).request_repaint();
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            if !ptr.is_null() {
                let _ = SetTimer(hwnd, TIMER_DISPLAY_CHANGE, 400, None);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DPICHANGED => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                let prev_dpi = state.eff_dpi.max(96.0);
                let suggested = &*(lparam.0 as *const RECT);
                let sw = suggested.right - suggested.left;
                let sh = suggested.bottom - suggested.top;
                let _ = SetWindowPos(
                    hwnd,
                    HWND::default(),
                    suggested.left,
                    suggested.top,
                    sw,
                    sh,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
                state.refresh_scale();
                if state.collapsed {
                    let ratio = state.eff_dpi / prev_dpi;
                    state.expanded_height_px = ((state.expanded_height_px as f32) * ratio)
                        .round()
                        .max(260.0) as i32;
                    let ch = state.collapsed_height_px();
                    let _ = SetWindowPos(
                        hwnd,
                        HWND::default(),
                        suggested.left,
                        suggested.top,
                        sw,
                        ch,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                }
                let (cw, ch) = state.client_px();
                state.resize_render_target(cw, ch);
                state.request_repaint();
            }
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                state.refresh_scale();
                state.save_window_rect();
                let mut rc = RECT::default();
                if GetWindowRect(hwnd, &mut rc).is_ok() {
                    let w = rc.right - rc.left;
                    let h = rc.bottom - rc.top;
                    state.on_secondary = is_rect_on_secondary_monitor(rc.left, rc.top, w, h);
                    state.relocated_from_secondary = false;
                    state.saved_secondary_rect = if state.on_secondary {
                        Some((rc.left, rc.top, w, h))
                    } else {
                        None
                    };
                }
                state.request_repaint();
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            if !ptr.is_null() {
                (*ptr).paint();
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                let px = (lparam.0 & 0xFFFF) as i16 as f32;
                let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let (w_px, h_px) = state.client_px();
                let edge = detect_resize_edge_for_state(
                    state.px_to_dip(px),
                    state.px_to_dip(py),
                    state.px_to_dip(w_px as f32),
                    state.px_to_dip(h_px as f32),
                    state.collapsed,
                );
                if edge != ResizeEdge::None {
                    state.resizing = edge;
                    let _ = GetCursorPos(&mut state.resize_start_cursor);
                    let _ = GetWindowRect(hwnd, &mut state.resize_start_rect);
                    let _ = SetCapture(hwnd);
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEMOVE => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                if state.resizing != ResizeEdge::None {
                    let mut cur = POINT::default();
                    let _ = GetCursorPos(&mut cur);
                    let dx = cur.x - state.resize_start_cursor.x;
                    let dy = cur.y - state.resize_start_cursor.y;
                    let mut l = state.resize_start_rect.left;
                    let mut t = state.resize_start_rect.top;
                    let mut r = state.resize_start_rect.right;
                    let mut b = state.resize_start_rect.bottom;
                    let min_w = (240.0 * state.eff_dpi / 96.0).round() as i32;
                    let min_h = (260.0 * state.eff_dpi / 96.0).round() as i32;

                    match state.resizing {
                        ResizeEdge::Left | ResizeEdge::TopLeft | ResizeEdge::BottomLeft => {
                            l = (l + dx).min(r - min_w);
                        }
                        ResizeEdge::Right | ResizeEdge::TopRight | ResizeEdge::BottomRight => {
                            r = (r + dx).max(l + min_w);
                        }
                        _ => {}
                    }
                    match state.resizing {
                        ResizeEdge::Top | ResizeEdge::TopLeft | ResizeEdge::TopRight => {
                            t = (t + dy).min(b - min_h);
                        }
                        ResizeEdge::Bottom | ResizeEdge::BottomLeft | ResizeEdge::BottomRight => {
                            b = (b + dy).max(t + min_h);
                        }
                        _ => {}
                    }
                    let _ = SetWindowPos(
                        hwnd,
                        HWND::default(),
                        l,
                        t,
                        r - l,
                        b - t,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    return LRESULT(0);
                }

                let px = (lparam.0 & 0xFFFF) as i16 as f32;
                let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                state.hover_x = state.px_to_dip(px);
                state.hover_y = state.px_to_dip(py);
                if !state.hover_inside {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                }
                state.hover_inside = true;
                state.request_repaint();
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                if state.resizing != ResizeEdge::None {
                    state.resizing = ResizeEdge::None;
                    state.save_window_rect();
                    let mut rc = RECT::default();
                    if GetWindowRect(hwnd, &mut rc).is_ok() {
                        let w = rc.right - rc.left;
                        let h = rc.bottom - rc.top;
                        state.on_secondary = is_rect_on_secondary_monitor(rc.left, rc.top, w, h);
                        state.relocated_from_secondary = false;
                        state.saved_secondary_rect = if state.on_secondary {
                            Some((rc.left, rc.top, w, h))
                        } else {
                            None
                        };
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if !ptr.is_null() {
                (*ptr).hover_inside = false;
                (*ptr).request_repaint();
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                let delta = ((wparam.0 >> 16) as i16) as f32;
                state.scroll_y = (state.scroll_y - delta * 0.45).clamp(0.0, state.max_scroll_y);
                state.request_repaint();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                if state.resizing != ResizeEdge::None {
                    state.resizing = ResizeEdge::None;
                    let _ = ReleaseCapture();
                    state.save_window_rect();
                    let mut rc = RECT::default();
                    if GetWindowRect(hwnd, &mut rc).is_ok() {
                        let w = rc.right - rc.left;
                        let h = rc.bottom - rc.top;
                        state.on_secondary = is_rect_on_secondary_monitor(rc.left, rc.top, w, h);
                        state.relocated_from_secondary = false;
                        state.saved_secondary_rect = if state.on_secondary {
                            Some((rc.left, rc.top, w, h))
                        } else {
                            None
                        };
                    }
                    return LRESULT(0);
                }

                let px = (lparam.0 & 0xFFFF) as i16 as f32;
                let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let x = state.px_to_dip(px);
                let y = state.px_to_dip(py);

                if let Some(btn) = state
                    .header_hits
                    .iter()
                    .find(|h| h.rect.contains(x, y))
                    .map(|h| h.btn)
                {
                    state.handle_header_click(btn);
                    return LRESULT(0);
                }

                if let Some(card) = state
                    .card_hits
                    .iter()
                    .find(|c| c.rect.contains(x, y))
                    .cloned()
                {
                    if card.dismiss_rect.contains(x, y) {
                        if let Ok(mut guard) = state.shared.lock() {
                            if guard.history.dismiss(&card.key) {
                                save_history(&guard.history);
                            }
                        }
                        state.request_repaint();
                    } else if card.toggle_read_rect.contains(x, y) {
                        let view_cid = {
                            state.shared.lock().ok().and_then(|guard| {
                                guard
                                    .history
                                    .items
                                    .iter()
                                    .find(|i| i.key == card.key && i.read)
                                    .and_then(|i| i.conversation_id.clone())
                            })
                        };
                        let current_view_secs = view_cid
                            .as_deref()
                            .and_then(crate::transcript::read_last_user_view_secs);
                        if let Ok(mut guard) = state.shared.lock() {
                            if guard
                                .history
                                .toggle_read_with_view_floor(&card.key, current_view_secs)
                                .is_some()
                            {
                                save_history(&guard.history);
                            }
                        }
                        state.request_repaint();
                    } else {
                        if let Ok(mut guard) = state.shared.lock() {
                            if guard.history.mark_read_single(&card.key) {
                                save_history(&guard.history);
                            }
                        }
                        let mut hint = card.conversation_hint.clone();
                        if hint.is_none() && card.kind == NotifKind::Approval {
                            if let Some(m) = crate::transcript::resolve_approval_match(
                                &card.body,
                                card.arrival_unix_secs,
                            ) {
                                if let Ok(mut guard) = state.shared.lock() {
                                    if guard.history.set_conversation_info(
                                        &card.key,
                                        Some(m.conversation_id),
                                        Some(m.hint.clone()),
                                    ) {
                                        save_history(&guard.history);
                                    }
                                }
                                hint = Some(m.hint);
                            }
                        }
                        state.request_repaint();
                        let _ = jump_to_antigravity_conversation(
                            hint.as_deref(),
                            state.config.auto_jump_conversation,
                            state.config.jump_enter_delay_ms,
                        );
                    }
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                let px = (lparam.0 & 0xFFFF) as i16 as f32;
                let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let x = state.px_to_dip(px);
                let y = state.px_to_dip(py);
                if let Some(card) = state
                    .card_hits
                    .iter()
                    .find(|c| c.rect.contains(x, y))
                    .cloned()
                {
                    if copy_to_clipboard(hwnd, &card.copy_text) {
                        state.show_toast("已复制到剪贴板");
                    }
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                if wparam.0 == TIMER_HIDE_TOAST {
                    let _ = KillTimer(hwnd, TIMER_HIDE_TOAST);
                    state.toast_text = None;
                } else if wparam.0 == TIMER_DISPLAY_CHANGE {
                    let _ = KillTimer(hwnd, TIMER_DISPLAY_CHANGE);
                    state.handle_display_change();
                    return LRESULT(0);
                }
                state.request_repaint();
            }
            LRESULT(0)
        }
        WM_APP_NOTIFS_UPDATED => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                let items = state.visible_items();
                let has_new_unread = items
                    .iter()
                    .any(|i| !i.read && !state.known_visible_keys.contains(&i.key));
                state.known_visible_keys = items.into_iter().map(|i| i.key).collect();
                if has_new_unread {
                    state.scroll_y = 0.0;
                    if state.collapsed {
                        state.expand();
                    }
                }
                state.request_repaint();
            }
            LRESULT(0)
        }
        WM_APP_SHOW_WINDOW => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                state.ensure_on_screen();
                if state.collapsed {
                    state.expand();
                }
            }
            let _ = ShowWindow(hwnd, SW_SHOW);
            if !ptr.is_null() {
                (*ptr).request_repaint();
            }
            LRESULT(0)
        }
        WM_TRAY_ICON => {
            if !ptr.is_null() {
                let evt = (lparam.0 & 0xFFFF) as u32;
                if evt == WM_LBUTTONUP {
                    (*ptr).toggle_visibility();
                } else if evt == WM_RBUTTONUP {
                    (*ptr).show_tray_menu();
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let _ = (wparam, lparam);
            LRESULT(0)
        }
        WM_DESTROY => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                state.stop_flag.store(true, Ordering::Relaxed);
                state.remove_tray_icon();
                if let Some(icon) = state.tray_icon.take() {
                    let _ = DestroyIcon(icon);
                }
                let _ = KillTimer(hwnd, TIMER_REFRESH_TIME);
                let _ = KillTimer(hwnd, TIMER_HIDE_TOAST);
                let _ = KillTimer(hwnd, TIMER_DISPLAY_CHANGE);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn run(
    config: AppConfig,
    shared: Arc<Mutex<SharedState>>,
    force_refresh: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
) -> HWND {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        let hinstance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let tray_icon = create_tray_icon();

        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            lpszClassName: WINDOW_CLASS_NAME,
            hCursor: cursor,
            hIcon: tray_icon.unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let fallback = default_secondary_right_rect();
        let (x, y, w, h) = match (config.x, config.y, config.width, config.height) {
            (Some(cx), Some(cy), Some(cw), Some(ch))
                if cw >= 180 && ch >= 200 && rect_intersects_any_monitor(cx, cy, cw, ch) =>
            {
                (cx, cy, cw, ch)
            }
            _ => (fallback.x, fallback.y, fallback.width, fallback.height),
        };

        let mut ex_style = WS_EX_TOOLWINDOW;
        if config.topmost {
            ex_style |= WS_EX_TOPMOST;
        }

        let hwnd = CreateWindowExW(
            ex_style,
            WINDOW_CLASS_NAME,
            w!("反重力通知"),
            WS_POPUP | WS_CLIPCHILDREN,
            x,
            y,
            w,
            h,
            None,
            None,
            hinstance,
            None,
        )
        .expect("create window");

        // Pure borderless AK/UI silhouette: no non-client frame, sharp corners, crisp border.
        let corner = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const _,
            std::mem::size_of_val(&corner) as u32,
        );
        let dark: i32 = 0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const _,
            std::mem::size_of_val(&dark) as u32,
        );
        const DWMWA_COLOR_NONE: u32 = 0xFFFFFFFE;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &DWMWA_COLOR_NONE as *const _ as *const _,
            std::mem::size_of_val(&DWMWA_COLOR_NONE) as u32,
        );

        let eff_dpi = effective_dpi_for_window(hwnd);
        let mut state = Box::new(AppState::new(
            hwnd,
            eff_dpi,
            config,
            shared.clone(),
            force_refresh.clone(),
            stop_flag.clone(),
            tray_icon,
        ));
        state.expanded_height_px = h;
        state.sync_known_visible_keys();
        state.on_secondary = is_rect_on_secondary_monitor(x, y, w, h);
        state.saved_secondary_rect = if state.on_secondary {
            Some((x, y, w, h))
        } else {
            None
        };
        state.add_tray_icon();
        let raw_ptr = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr as isize);

        let _ = SetWindowPos(
            hwnd,
            if (*raw_ptr).config.topmost {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            },
            x,
            y,
            w,
            h,
            SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        let _ = SetTimer(hwnd, TIMER_REFRESH_TIME, 30_000, None);

        let shared_for_ann = shared.clone();
        let stop_for_ann = stop_flag.clone();
        crate::wpn::spawn_watcher(hwnd.0 as isize, shared, force_refresh, stop_flag);
        crate::wpn::spawn_annotation_watcher(hwnd.0 as isize, shared_for_ann, stop_for_ann);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        hwnd
    }
}
