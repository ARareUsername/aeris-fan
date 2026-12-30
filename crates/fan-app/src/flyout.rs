use crate::theme::{
    configure_crisp_rt, crisp_stroke, enable_per_monitor_dpi, snap_half_px, snap_px, Palette,
    Spring,
};
use fan_core::{
    BackdropMode, Config, CurvePoint, FanCurve, FanMode, IpcRequest, IpcResponse, Profile,
    ServiceState,
};
use std::collections::BTreeMap;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_GDI_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmFlush, DwmSetWindowAttribute, DWMWINDOWATTRIBUTE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    GetDC, GetDeviceCaps, InvalidateRect, ReleaseDC, ValidateRect, LOGPIXELSX,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetClientRect,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, KillTimer, LoadCursorW, PostMessageW,
    PostQuitMessage, RegisterClassW, SetCursor, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, TranslateMessage,
    CS_DBLCLKS, GWLP_USERDATA, HTCLIENT, HWND_TOPMOST, IDC_ARROW, IDC_HAND, MSG, SM_CYSCREEN,
    SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_RESTORE, SW_SHOW,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_ACTIVATE, WM_APP, WM_CLOSE, WM_DESTROY, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SETCURSOR, WM_SETTINGCHANGE, WM_SIZE,
    WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const WM_APP_ANIM: u32 = WM_APP + 11;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const FLYOUT_CLASS_NAME: PCWSTR = w!("AerisFanFlyoutWindow");
const UI_CLASS_NAME: PCWSTR = w!("AerisFanUiWindow");

const TIMER_REFRESH: usize = 1;
const REFRESH_MS: u32 = 1000;
const MANUAL_SEND_THROTTLE: Duration = Duration::from_millis(100);

const DWMWA_USE_IMMERSIVE_DARK_MODE_ATTR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(20);
const DWMWA_WINDOW_CORNER_PREFERENCE_ATTR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(33);
const DWMWA_SYSTEMBACKDROP_TYPE_ATTR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(38);
const DWMWCP_ROUND: u32 = 2;
const DWMSBT_NONE: u32 = 1;
const DWMSBT_TRANSIENTWINDOW: u32 = 3;
const DWMSBT_TABBEDWINDOW: u32 = 4;

const VK_ESCAPE_CODE: usize = 0x1B;

// Layout constants (DIPs)
const FLYOUT_W: f32 = 340.0;
const PAD: f32 = 14.0;
const GAP: f32 = 10.0;
const INNER_L: f32 = PAD;
const INNER_R: f32 = FLYOUT_W - PAD;
const ANCHOR_MARGIN: f32 = 12.0;

const TELEMETRY_H: f32 = 68.0;
const MODE_H: f32 = 34.0;
const CURVE_ROW_H: f32 = 36.0;
const DROPDOWN_ITEM_H: f32 = 28.0;
const DROPDOWN_PAD: f32 = 4.0;
const MANUAL_CARD_H: f32 = 68.0;
const GAME_ROW_H: f32 = 46.0;
const FOOTER_H: f32 = 34.0;

#[derive(Clone, Copy, PartialEq)]
struct Rect {
    l: f32,
    t: f32,
    r: f32,
    b: f32,
}

impl Rect {
    const fn new(l: f32, t: f32, r: f32, b: f32) -> Self {
        Self { l, t, r, b }
    }
    fn w(self) -> f32 {
        self.r - self.l
    }
    fn cy(self) -> f32 {
        (self.t + self.b) * 0.5
    }
    fn contains(self, x: f32, y: f32) -> bool {
        x >= self.l && x <= self.r && y >= self.t && y <= self.b
    }
    fn d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.l,
            top: self.t,
            right: self.r,
            bottom: self.b,
        }
    }
    fn rr(self, radius: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT {
            rect: self.d2d(),
            radiusX: radius,
            radiusY: radius,
        }
    }
    fn rr_stroke(self, radius: f32, scale: f32) -> (D2D1_ROUNDED_RECT, f32) {
        let (w, inset) = crisp_stroke(scale);
        let r = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: snap_px(self.l, scale) + inset,
                top: snap_px(self.t, scale) + inset,
                right: snap_px(self.r, scale) - inset,
                bottom: snap_px(self.b, scale) - inset,
            },
            radiusX: (radius - inset).max(0.0),
            radiusY: (radius - inset).max(0.0),
        };
        (r, w)
    }
}

fn seg_item_rect(track: Rect, count: usize, idx: usize) -> Rect {
    let pad = 3.0;
    let w = (track.w() - pad * 2.0) / count.max(1) as f32;
    let l = track.l + pad + idx as f32 * w;
    Rect::new(l, track.t + pad, l + w, track.b - pad)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FanUiMode {
    Auto,
    Curve,
    Manual,
    Max,
}

impl FanUiMode {
    fn index(self) -> usize {
        match self {
            FanUiMode::Auto => 0,
            FanUiMode::Curve => 1,
            FanUiMode::Manual => 2,
            FanUiMode::Max => 3,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SliderDrag {
    Cpu,
    Gpu,
}

struct FlyoutLayout {
    total_h: f32,
    telemetry: Rect,
    mode_track: Rect,
    curve_card: Option<Rect>,
    curve_drop: Option<Rect>,
    dropdown_box: Option<Rect>,
    manual_card: Option<Rect>,
    slider_cpu: Option<Rect>,
    slider_gpu: Option<Rect>,
    game_row: Rect,
    game_toggle: Rect,
    footer_btn: Rect,
}

fn compute_layout(mode: FanUiMode, dropdown_open: bool, profile_count: usize) -> FlyoutLayout {
    let mut y = PAD;
    let telemetry = Rect::new(INNER_L, y, INNER_R, y + TELEMETRY_H);
    y += TELEMETRY_H + GAP;

    let mode_track = Rect::new(INNER_L, y, INNER_R, y + MODE_H);
    y += MODE_H + GAP;

    let mut curve_card = None;
    let mut curve_drop = None;
    let mut dropdown_box = None;
    let mut manual_card = None;
    let mut slider_cpu = None;
    let mut slider_gpu = None;

    match mode {
        FanUiMode::Curve => {
            let row = Rect::new(INNER_L, y, INNER_R, y + CURVE_ROW_H);
            let drop = Rect::new(INNER_L + 116.0, y + 4.0, INNER_R - 8.0, y + CURVE_ROW_H - 4.0);
            curve_card = Some(row);
            curve_drop = Some(drop);
            y += CURVE_ROW_H;
            if dropdown_open && profile_count > 0 {
                let list_h = profile_count as f32 * DROPDOWN_ITEM_H + DROPDOWN_PAD * 2.0;
                dropdown_box = Some(Rect::new(INNER_L, y + 4.0, INNER_R, y + 4.0 + list_h));
                y += 4.0 + list_h;
            }
            y += GAP;
        }
        FanUiMode::Manual => {
            let card = Rect::new(INNER_L, y, INNER_R, y + MANUAL_CARD_H);
            let s_cpu = Rect::new(INNER_L + 48.0, y + 10.0, INNER_R - 46.0, y + 30.0);
            let s_gpu = Rect::new(INNER_L + 48.0, y + 38.0, INNER_R - 46.0, y + 58.0);
            manual_card = Some(card);
            slider_cpu = Some(s_cpu);
            slider_gpu = Some(s_gpu);
            y += MANUAL_CARD_H + GAP;
        }
        FanUiMode::Auto | FanUiMode::Max => {}
    }

    let game_row = Rect::new(INNER_L, y, INNER_R, y + GAME_ROW_H);
    let tog_w = 40.0;
    let tog_h = 22.0;
    let tog_y = game_row.cy() - tog_h * 0.5;
    let game_toggle = Rect::new(INNER_R - 12.0 - tog_w, tog_y, INNER_R - 12.0, tog_y + tog_h);
    y += GAME_ROW_H + GAP;

    let footer_btn = Rect::new(INNER_L, y, INNER_R, y + FOOTER_H);
    y += FOOTER_H + PAD;

    FlyoutLayout {
        total_h: y,
        telemetry,
        mode_track,
        curve_card,
        curve_drop,
        dropdown_box,
        manual_card,
        slider_cpu,
        slider_gpu,
        game_row,
        game_toggle,
        footer_btn,
    }
}

fn dropdown_item_rect(box_rect: Rect, idx: usize) -> Rect {
    let top = box_rect.t + DROPDOWN_PAD + idx as f32 * DROPDOWN_ITEM_H;
    Rect::new(box_rect.l + 4.0, top, box_rect.r - 4.0, top + DROPDOWN_ITEM_H)
}

struct FlyoutFonts {
    temp_big: IDWriteTextFormat,
    body: IDWriteTextFormat,
    body_semi: IDWriteTextFormat,
    body_center: IDWriteTextFormat,
    body_semi_center: IDWriteTextFormat,
    small: IDWriteTextFormat,
    small_right: IDWriteTextFormat,
    small_center: IDWriteTextFormat,
}

struct FlyoutState {
    hwnd: HWND,
    dpi_scale: f32,
    win_h: f32,
    ready_to_dismiss: bool,
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    rt: Option<ID2D1HwndRenderTarget>,
    fonts: FlyoutFonts,
    palette: Palette,

    service_online: bool,
    live_state: Option<ServiceState>,
    config: Config,

    fan_mode: FanUiMode,
    curve_profiles: Vec<String>,
    last_curve_profile: String,
    dropdown_open: bool,

    manual_cpu_pct: u8,
    manual_gpu_pct: u8,
    slider_drag: Option<SliderDrag>,
    last_manual_send: Option<Instant>,

    sp_mode_x: Spring,
    sp_manual_cpu: Spring,
    sp_manual_gpu: Spring,
    sp_tog_game_mode: Spring,
    vblank_sync: Arc<(Mutex<(bool, bool)>, Condvar)>,
    last_anim: Instant,

    mouse_pos: (f32, f32),
    tracking_leave: bool,
}

pub fn run_flyout() -> Result<(), String> {
    unsafe {
        // Single-instance toggle: clicking tray/pin again closes the existing flyout.
        if let Ok(existing) = FindWindowW(FLYOUT_CLASS_NAME, None) {
            if !existing.0.is_null() {
                let _ = PostMessageW(existing, WM_CLOSE, WPARAM(0), LPARAM(0));
                return Ok(());
            }
        }

        enable_per_monitor_dpi();
        let hinstance = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;

        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(flyout_wndproc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: FLYOUT_CLASS_NAME,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hdc = GetDC(HWND::default());
        let dpi = if !hdc.0.is_null() {
            let d = GetDeviceCaps(hdc, LOGPIXELSX);
            let _ = ReleaseDC(HWND::default(), hdc);
            if d > 0 { d } else { 96 }
        } else {
            96
        };
        let sys_scale = dpi as f32 / 96.0;

        let mut live_state = None;
        let mut service_online = false;

        if let Ok(IpcResponse::Ok {
            state: Some(st), ..
        }) = crate::ipc::send_request(&IpcRequest::GetState)
        {
            live_state = Some(st);
            service_online = true;
        }
        let config = if let Ok(IpcResponse::Ok {
            config: Some(cfg), ..
        }) = crate::ipc::send_request(&IpcRequest::GetConfig)
        {
            service_online = true;
            cfg
        } else {
            fan_core::config::load_or_default(&fan_core::config_path())
                .unwrap_or_else(|_| fallback_config())
        };

        let scale = sys_scale * config.ui.effective_scale_factor();

        let curve_profiles = list_curve_profiles(&config);
        let active_name = live_state
            .as_ref()
            .map(|s| s.active_profile.to_ascii_lowercase())
            .unwrap_or_else(|| "auto".into());
        let fan_mode = if active_name == "auto" {
            FanUiMode::Auto
        } else if active_name == "manual" {
            FanUiMode::Manual
        } else if active_name == "max" {
            FanUiMode::Max
        } else {
            FanUiMode::Curve
        };
        let last_curve_profile = if curve_profiles.iter().any(|p| p == &active_name) {
            active_name
        } else {
            curve_profiles
                .first()
                .cloned()
                .unwrap_or_else(|| "gaming".into())
        };
        let manual_cpu_pct = live_state
            .as_ref()
            .map(|s| s.target_cpu_pct)
            .unwrap_or(50)
            .min(100);
        let manual_gpu_pct = live_state
            .as_ref()
            .map(|s| s.target_gpu_pct)
            .unwrap_or(50)
            .min(100);

        let initial_layout = compute_layout(fan_mode, false, curve_profiles.len());
        let (x, y, phys_w, phys_h) = anchored_rect(initial_layout.total_h, scale);

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            FLYOUT_CLASS_NAME,
            w!("aeris-fan quick"),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            phys_w,
            phys_h,
            HWND::default(),
            None,
            hinstance,
            None,
        )
        .map_err(|e| format!("CreateWindowExW: {e}"))?;

        let backdrop = config.ui.effective_backdrop();
        let palette = Palette::from_ui(config.ui.theme, backdrop, &config.ui.accent);
        apply_dwm(hwnd, palette.is_dark, backdrop);

        let vblank_sync = Arc::new((Mutex::new((false, false)), Condvar::new()));
        let vb_clone = Arc::clone(&vblank_sync);
        let hwnd_raw = hwnd.0 as isize;
        std::thread::spawn(move || {
            let (lock, cv) = &*vb_clone;
            loop {
                let mut guard = match lock.lock() {
                    Ok(g) => g,
                    Err(_) => break,
                };
                while !guard.0 && !guard.1 {
                    guard = match cv.wait(guard) {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                }
                if guard.1 {
                    break;
                }
                drop(guard);
                let _ = DwmFlush();
                let _ = PostMessageW(HWND(hwnd_raw as _), WM_APP_ANIM, WPARAM(0), LPARAM(0));
            }
        });

        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
            .map_err(|e| format!("D2D1CreateFactory: {e}"))?;
        let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
            .map_err(|e| format!("DWriteCreateFactory: {e}"))?;
        let fonts = create_fonts(&dwrite, &config.ui.font)?;

        let state = Box::new(FlyoutState {
            hwnd,
            dpi_scale: scale,
            win_h: initial_layout.total_h,
            ready_to_dismiss: false,
            d2d,
            dwrite,
            rt: None,
            fonts,
            palette,
            service_online,
            live_state,
            sp_tog_game_mode: Spring::new(if config.game_detection.enabled { 1.0 } else { 0.0 }),
            config,
            fan_mode,
            curve_profiles,
            last_curve_profile,
            dropdown_open: false,
            manual_cpu_pct,
            manual_gpu_pct,
            slider_drag: None,
            last_manual_send: None,
            sp_mode_x: Spring::new(fan_mode.index() as f32),
            sp_manual_cpu: Spring::new(manual_cpu_pct as f32 / 100.0),
            sp_manual_gpu: Spring::new(manual_gpu_pct as f32 / 100.0),
            vblank_sync,
            last_anim: Instant::now(),
            mouse_pos: (-1.0, -1.0),
            tracking_leave: false,
        });
        let state_ptr = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        if let Some(st) = get_flyout(hwnd) {
            st.ready_to_dismiss = true;
        }
        SetTimer(hwnd, TIMER_REFRESH, REFRESH_MS, None);
        let _ = InvalidateRect(hwnd, None, false);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Ok(())
    }
}

unsafe fn anchored_rect(height_dip: f32, scale: f32) -> (i32, i32, i32, i32) {
    let mut work = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    let _ = SystemParametersInfoW(
        SPI_GETWORKAREA,
        0,
        Some(&mut work as *mut _ as *mut _),
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
    );
    let screen_h = GetSystemMetrics(SM_CYSCREEN);
    let phys_w = (FLYOUT_W * scale).round() as i32;
    let phys_h = (height_dip * scale).round() as i32;
    let margin = (ANCHOR_MARGIN * scale).round() as i32;
    // When taskbar is auto-hidden or replaced (e.g. Smooth), SPI_GETWORKAREA covers the full
    // screen height. Reserve clearance so the flyout floats cleanly above the bar.
    let bottom_margin = if screen_h > 0 && work.bottom >= screen_h {
        (68.0 * scale).round() as i32
    } else {
        margin
    };
    let x = work.right - phys_w - margin;
    let y = work.bottom - phys_h - bottom_margin;
    (x, y, phys_w, phys_h)
}

unsafe fn sync_window_size(st: &mut FlyoutState) {
    let layout = compute_layout(st.fan_mode, st.dropdown_open, st.curve_profiles.len());
    if (layout.total_h - st.win_h).abs() < 0.5 {
        return;
    }
    st.win_h = layout.total_h;
    let (x, y, phys_w, phys_h) = anchored_rect(st.win_h, st.dpi_scale);
    let _ = SetWindowPos(
        st.hwnd,
        HWND_TOPMOST,
        x,
        y,
        phys_w,
        phys_h,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
    if let Some(rt) = &st.rt {
        let _ = rt.Resize(&D2D_SIZE_U {
            width: phys_w.max(1) as u32,
            height: phys_h.max(1) as u32,
        });
    }
}

unsafe fn apply_dwm(hwnd: HWND, is_dark: bool, backdrop_mode: BackdropMode) {
    let dark: BOOL = is_dark.into();
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE_ATTR,
        &dark as *const _ as *const _,
        std::mem::size_of::<BOOL>() as u32,
    );
    let corner = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE_ATTR,
        &corner as *const _ as *const _,
        std::mem::size_of::<u32>() as u32,
    );
    let backdrop = match backdrop_mode {
        BackdropMode::Live => DWMSBT_TRANSIENTWINDOW,
        BackdropMode::Wallpaper => DWMSBT_TABBEDWINDOW,
        BackdropMode::Solid => DWMSBT_NONE,
    };
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_SYSTEMBACKDROP_TYPE_ATTR,
        &backdrop as *const _ as *const _,
        std::mem::size_of::<u32>() as u32,
    );
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
}

unsafe fn create_fonts(dwrite: &IDWriteFactory, family: &str) -> Result<FlyoutFonts, String> {
    let fam = HSTRING::from(family);
    let make = |size: f32, weight, align| -> Result<IDWriteTextFormat, String> {
        let fmt = dwrite
            .CreateTextFormat(
                &fam,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )
            .map_err(|e| format!("CreateTextFormat: {e}"))?;
        let _ = fmt.SetTextAlignment(align);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        Ok(fmt)
    };

    Ok(FlyoutFonts {
        temp_big: make(21.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING)?,
        body: make(12.5, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING)?,
        body_semi: make(12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING)?,
        body_center: make(12.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER)?,
        body_semi_center: make(12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER)?,
        small: make(11.0, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING)?,
        small_right: make(11.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_TRAILING)?,
        small_center: make(11.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER)?,
    })
}

fn ensure_anim(st: &mut FlyoutState) {
    if !st.config.ui.animations {
        return;
    }
    st.last_anim = Instant::now();
    let (lock, cv) = &*st.vblank_sync;
    if let Ok(mut guard) = lock.lock() {
        if !guard.0 {
            guard.0 = true;
            cv.notify_one();
        }
    }
}

fn step_animations(st: &mut FlyoutState) {
    let now = Instant::now();
    let dt = now
        .saturating_duration_since(st.last_anim)
        .as_secs_f32()
        .clamp(0.001, 0.033);
    st.last_anim = now;
    let mut moving = false;
    moving |= st.sp_mode_x.step(dt);
    moving |= st.sp_manual_cpu.step(dt);
    moving |= st.sp_manual_gpu.step(dt);
    moving |= st.sp_tog_game_mode.step(dt);

    if !moving {
        let (lock, _cv) = &*st.vblank_sync;
        if let Ok(mut guard) = lock.lock() {
            guard.0 = false;
        }
    }
}

unsafe fn get_flyout<'a>(hwnd: HWND) -> Option<&'a mut FlyoutState> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if ptr == 0 {
        None
    } else {
        Some(&mut *(ptr as *mut FlyoutState))
    }
}

unsafe extern "system" fn flyout_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) == 0 {
                if let Some(st) = get_flyout(hwnd) {
                    if st.ready_to_dismiss {
                        let _ = DestroyWindow(hwnd);
                        return LRESULT(0);
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == VK_ESCAPE_CODE {
                if let Some(st) = get_flyout(hwnd) {
                    if st.dropdown_open {
                        st.dropdown_open = false;
                        sync_window_size(st);
                        let _ = InvalidateRect(hwnd, None, false);
                    } else {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            if let Some(st) = get_flyout(hwnd) {
                let bd = st.config.ui.effective_backdrop();
                st.palette =
                    Palette::from_ui(st.config.ui.theme, bd, &st.config.ui.accent);
                apply_dwm(hwnd, st.palette.is_dark, bd);
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_SIZE => {
            if let Some(st) = get_flyout(hwnd) {
                if let Some(rt) = &st.rt {
                    let w = (lparam.0 & 0xFFFF) as u32;
                    let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
                    let _ = rt.Resize(&D2D_SIZE_U {
                        width: w.max(1),
                        height: h.max(1),
                    });
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_REFRESH => {
            if let Some(st) = get_flyout(hwnd) {
                refresh_state(st);
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_APP_ANIM => {
            if let Some(st) = get_flyout(hwnd) {
                step_animations(st);
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            if let Some(st) = get_flyout(hwnd) {
                paint(st);
            }
            let _ = ValidateRect(hwnd, None);
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if let Some(st) = get_flyout(hwnd) {
                if (lparam.0 & 0xFFFF) as u32 == HTCLIENT as u32 {
                    let (mx, my) = st.mouse_pos;
                    let cur = if is_interactive_at(st, mx, my) {
                        IDC_HAND
                    } else {
                        IDC_ARROW
                    };
                    if let Ok(hcur) = LoadCursorW(None, cur) {
                        SetCursor(hcur);
                        return LRESULT(1);
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEMOVE => {
            if let Some(st) = get_flyout(hwnd) {
                if !st.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    st.tracking_leave = true;
                }
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / st.dpi_scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.dpi_scale;
                st.mouse_pos = (x, y);

                if let Some(drag) = st.slider_drag {
                    update_manual_slider(st, drag, x, false);
                }
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            if let Some(st) = get_flyout(hwnd) {
                st.tracking_leave = false;
                st.mouse_pos = (-1.0, -1.0);
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if let Some(st) = get_flyout(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / st.dpi_scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.dpi_scale;
                st.mouse_pos = (x, y);
                handle_click(st, x, y);
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(st) = get_flyout(hwnd) {
                if let Some(drag) = st.slider_drag.take() {
                    let _ = ReleaseCapture();
                    let x = (lparam.0 & 0xFFFF) as i16 as f32 / st.dpi_scale;
                    update_manual_slider(st, drag, x, true);
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_REFRESH);
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if ptr != 0 {
                let st = Box::from_raw(ptr as *mut FlyoutState);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let (lock, cv) = &*st.vblank_sync;
                if let Ok(mut guard) = lock.lock() {
                    guard.1 = true;
                    cv.notify_all();
                }
                drop(st);
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn refresh_state(st: &mut FlyoutState) {
    match crate::ipc::send_request(&IpcRequest::GetState) {
        Ok(IpcResponse::Ok {
            state: Some(live), ..
        }) => {
            let active = live.active_profile.to_ascii_lowercase();
            let mode = if active == "auto" {
                FanUiMode::Auto
            } else if active == "manual" {
                FanUiMode::Manual
            } else if active == "max" {
                FanUiMode::Max
            } else {
                FanUiMode::Curve
            };
            if st.slider_drag.is_none() {
                if mode != st.fan_mode {
                    st.fan_mode = mode;
                    if mode != FanUiMode::Curve {
                        st.dropdown_open = false;
                    }
                    st.sp_mode_x
                        .set_target(mode.index() as f32, st.config.ui.animations);
                    ensure_anim(st);
                    unsafe {
                        sync_window_size(st);
                    }
                }
                if mode == FanUiMode::Curve && st.curve_profiles.iter().any(|p| p == &active) {
                    st.last_curve_profile = active;
                }
                if mode == FanUiMode::Manual {
                    st.manual_cpu_pct = live.target_cpu_pct.min(100);
                    st.manual_gpu_pct = live.target_gpu_pct.min(100);
                    st.sp_manual_cpu
                        .set_target(st.manual_cpu_pct as f32 / 100.0, st.config.ui.animations);
                    st.sp_manual_gpu
                        .set_target(st.manual_gpu_pct as f32 / 100.0, st.config.ui.animations);
                    ensure_anim(st);
                }
            }
            st.live_state = Some(live);
            st.service_online = true;
        }
        _ => {
            st.service_online = false;
        }
    }
}

fn is_interactive_at(st: &FlyoutState, x: f32, y: f32) -> bool {
    let layout = compute_layout(st.fan_mode, st.dropdown_open, st.curve_profiles.len());
    if layout.mode_track.contains(x, y)
        || layout.game_toggle.contains(x, y)
        || layout.footer_btn.contains(x, y)
    {
        return true;
    }
    if let Some(drop) = layout.curve_drop {
        if drop.contains(x, y) {
            return true;
        }
    }
    if let Some(box_r) = layout.dropdown_box {
        if box_r.contains(x, y) {
            return true;
        }
    }
    if let Some(s) = layout.slider_cpu {
        if s.contains(x, y) {
            return true;
        }
    }
    if let Some(s) = layout.slider_gpu {
        if s.contains(x, y) {
            return true;
        }
    }
    false
}

unsafe fn handle_click(st: &mut FlyoutState, x: f32, y: f32) {
    let layout = compute_layout(st.fan_mode, st.dropdown_open, st.curve_profiles.len());

    // Inline curve dropdown items
    if st.dropdown_open {
        if let Some(box_r) = layout.dropdown_box {
            if box_r.contains(x, y) {
                for i in 0..st.curve_profiles.len() {
                    if dropdown_item_rect(box_r, i).contains(x, y) {
                        let chosen = st.curve_profiles[i].clone();
                        st.last_curve_profile = chosen.clone();
                        st.dropdown_open = false;
                        sync_window_size(st);
                        let _ = crate::ipc::send_request(&IpcRequest::SetProfile {
                            name: chosen,
                            manual: true,
                        });
                        refresh_state(st);
                        return;
                    }
                }
                return;
            }
        }
    }

    // Mode segmented pill
    if layout.mode_track.contains(x, y) {
        for i in 0..4 {
            if seg_item_rect(layout.mode_track, 4, i).contains(x, y) {
                let target_mode = match i {
                    0 => FanUiMode::Auto,
                    1 => FanUiMode::Curve,
                    2 => FanUiMode::Manual,
                    _ => FanUiMode::Max,
                };
                st.fan_mode = target_mode;
                st.dropdown_open = false;
                st.sp_mode_x
                    .set_target(target_mode.index() as f32, st.config.ui.animations);
                ensure_anim(st);
                sync_window_size(st);

                match target_mode {
                    FanUiMode::Auto => {
                        let _ = crate::ipc::send_request(&IpcRequest::SetProfile {
                            name: "auto".into(),
                            manual: true,
                        });
                    }
                    FanUiMode::Max => {
                        let _ = crate::ipc::send_request(&IpcRequest::SetProfile {
                            name: "max".into(),
                            manual: true,
                        });
                    }
                    FanUiMode::Curve => {
                        let prof = st.last_curve_profile.clone();
                        let _ = crate::ipc::send_request(&IpcRequest::SetProfile {
                            name: prof,
                            manual: true,
                        });
                    }
                    FanUiMode::Manual => {
                        let _ = crate::ipc::send_request(&IpcRequest::SetManualSpeed {
                            cpu_pct: st.manual_cpu_pct,
                            gpu_pct: st.manual_gpu_pct,
                        });
                    }
                }
                refresh_state(st);
                return;
            }
        }
    }

    // Curve profile dropdown button
    if let Some(drop) = layout.curve_drop {
        if drop.contains(x, y) {
            st.dropdown_open = !st.dropdown_open;
            sync_window_size(st);
            return;
        }
    }

    // Collapse dropdown if clicking elsewhere
    if st.dropdown_open {
        st.dropdown_open = false;
        sync_window_size(st);
    }

    // Manual sliders
    if let Some(s_cpu) = layout.slider_cpu {
        if s_cpu.contains(x, y) {
            st.slider_drag = Some(SliderDrag::Cpu);
            let _ = SetCapture(st.hwnd);
            update_manual_slider(st, SliderDrag::Cpu, x, false);
            return;
        }
    }
    if let Some(s_gpu) = layout.slider_gpu {
        if s_gpu.contains(x, y) {
            st.slider_drag = Some(SliderDrag::Gpu);
            let _ = SetCapture(st.hwnd);
            update_manual_slider(st, SliderDrag::Gpu, x, false);
            return;
        }
    }

    // Game Mode toggle
    if layout.game_toggle.contains(x, y) {
        st.config.game_detection.enabled = !st.config.game_detection.enabled;
        st.sp_tog_game_mode.set_target(
            if st.config.game_detection.enabled { 1.0 } else { 0.0 },
            st.config.ui.animations,
        );
        ensure_anim(st);
        let _ = crate::ipc::send_request(&IpcRequest::SaveConfig {
            config: st.config.clone(),
        });
        return;
    }

    // Footer button: open/focus full UI and close flyout
    if layout.footer_btn.contains(x, y) {
        if let Ok(existing) = FindWindowW(UI_CLASS_NAME, None) {
            if !existing.0.is_null() {
                let _ = ShowWindow(existing, SW_RESTORE);
                let _ = SetForegroundWindow(existing);
                let _ = DestroyWindow(st.hwnd);
                return;
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            let _ = Command::new(exe)
                .arg("--ui")
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
        let _ = DestroyWindow(st.hwnd);
    }
}

fn update_manual_slider(st: &mut FlyoutState, drag: SliderDrag, x: f32, force_send: bool) {
    let layout = compute_layout(st.fan_mode, st.dropdown_open, st.curve_profiles.len());
    let track = match drag {
        SliderDrag::Cpu => layout.slider_cpu,
        SliderDrag::Gpu => layout.slider_gpu,
    };
    let Some(track) = track else {
        return;
    };
    let frac = ((x - track.l) / track.w()).clamp(0.0, 1.0);
    let pct = (frac * 100.0).round() as u8;

    match drag {
        SliderDrag::Cpu => {
            st.manual_cpu_pct = pct;
            st.sp_manual_cpu.set_target(pct as f32 / 100.0, false);
        }
        SliderDrag::Gpu => {
            st.manual_gpu_pct = pct;
            st.sp_manual_gpu.set_target(pct as f32 / 100.0, false);
        }
    }

    let should_send = force_send
        || st
            .last_manual_send
            .map(|t| t.elapsed() >= MANUAL_SEND_THROTTLE)
            .unwrap_or(true);
    if should_send {
        st.last_manual_send = Some(Instant::now());
        let _ = crate::ipc::send_request(&IpcRequest::SetManualSpeed {
            cpu_pct: st.manual_cpu_pct,
            gpu_pct: st.manual_gpu_pct,
        });
    }
}

unsafe fn ensure_rt(st: &mut FlyoutState) -> Result<(), String> {
    if st.rt.is_some() {
        return Ok(());
    }
    let mut rc = RECT::default();
    let _ = GetClientRect(st.hwnd, &mut rc);
    let size = D2D_SIZE_U {
        width: (rc.right - rc.left).max(1) as u32,
        height: (rc.bottom - rc.top).max(1) as u32,
    };
    let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: st.dpi_scale * 96.0,
        dpiY: st.dpi_scale * 96.0,
        ..Default::default()
    };
    let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
        hwnd: st.hwnd,
        pixelSize: size,
        presentOptions: D2D1_PRESENT_OPTIONS_NONE,
    };
    let rt = st
        .d2d
        .CreateHwndRenderTarget(&rt_props, &hwnd_props)
        .map_err(|e| format!("CreateHwndRenderTarget: {e}"))?;
    configure_crisp_rt(&rt, &st.dwrite, st.dpi_scale);
    st.rt = Some(rt);
    Ok(())
}

unsafe fn brush(rt: &ID2D1HwndRenderTarget, color: D2D1_COLOR_F) -> Option<ID2D1SolidColorBrush> {
    // Direct2D solid brushes expect straight (non-premultiplied) RGBA.
    rt.CreateSolidColorBrush(&color, None).ok()
}

unsafe fn draw_text(
    rt: &ID2D1HwndRenderTarget,
    text: &str,
    fmt: &IDWriteTextFormat,
    rect: Rect,
    b: &ID2D1SolidColorBrush,
) {
    let utf16: Vec<u16> = text.encode_utf16().collect();
    rt.DrawText(
        &utf16,
        fmt,
        &rect.d2d(),
        b,
        D2D1_DRAW_TEXT_OPTIONS_NONE,
        DWRITE_MEASURING_MODE_GDI_NATURAL,
    );
}

unsafe fn draw_toggle(rt: &ID2D1HwndRenderTarget, rect: Rect, t: f32, p: &Palette) {
    let k = t.clamp(0.0, 1.0);
    let track_col = D2D1_COLOR_F {
        r: p.pill_track.r + (p.accent.r - p.pill_track.r) * k,
        g: p.pill_track.g + (p.accent.g - p.pill_track.g) * k,
        b: p.pill_track.b + (p.accent.b - p.pill_track.b) * k,
        a: p.pill_track.a + (p.accent.a - p.pill_track.a) * k,
    };
    if let Some(tb) = brush(rt, track_col) {
        rt.FillRoundedRectangle(&rect.rr(11.0), &tb);
    }
    let kx = rect.l + 11.0 + k * (rect.w() - 22.0);
    let thumb_col = if k > 0.5 {
        p.toggle_thumb
    } else if p.is_dark {
        D2D1_COLOR_F {
            r: 0.92,
            g: 0.92,
            b: 0.92,
            a: 0.90,
        }
    } else {
        D2D1_COLOR_F {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.98,
        }
    };
    if let Some(kb) = brush(rt, thumb_col) {
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: kx,
                    y: rect.cy(),
                },
                radiusX: 8.0,
                radiusY: 8.0,
            },
            &kb,
        );
    }
}

unsafe fn draw_segmented(
    rt: &ID2D1HwndRenderTarget,
    fonts: &FlyoutFonts,
    track: Rect,
    labels: &[&str],
    spring_pos: f32,
    active_idx: usize,
    mx: f32,
    my: f32,
    p: &Palette,
) {
    if let Some(tb) = brush(rt, p.pill_track) {
        rt.FillRoundedRectangle(&track.rr(10.0), &tb);
    }
    if let Some(br) = brush(rt, p.row_border) {
        let mut dpi_x = 96.0;
        let mut dpi_y = 96.0;
        rt.GetDpi(&mut dpi_x, &mut dpi_y);
        let (rr, sw) = track.rr_stroke(10.0, (dpi_x / 96.0).max(1.0));
        rt.DrawRoundedRectangle(&rr, &br, sw, None);
    }
    let pad = 3.0;
    let w = (track.w() - pad * 2.0) / labels.len().max(1) as f32;
    let raw_l = track.l + pad + spring_pos * w;
    let raw_r = raw_l + w;
    let ind_l = raw_l.max(track.l + pad);
    let ind_r = raw_r.min(track.r - pad);
    let ind = Rect::new(ind_l, track.t + pad, ind_r.max(ind_l), track.b - pad);
    if let Some(ab) = brush(rt, p.pill_active) {
        rt.FillRoundedRectangle(&ind.rr(7.5), &ab);
    }
    if let (Some(bt), Some(bm), Some(bh)) = (
        brush(rt, p.text),
        brush(rt, p.text_muted),
        brush(rt, p.pill_hover),
    ) {
        for (i, label) in labels.iter().enumerate() {
            let r = seg_item_rect(track, labels.len(), i);
            if i != active_idx && r.contains(mx, my) {
                rt.FillRoundedRectangle(&r.rr(7.5), &bh);
            }
            let fmt = if i == active_idx {
                &fonts.body_semi_center
            } else {
                &fonts.body_center
            };
            let col = if i == active_idx { &bt } else { &bm };
            draw_text(rt, label, fmt, r, col);
        }
    }
}

unsafe fn paint(st: &mut FlyoutState) {
    if ensure_rt(st).is_err() {
        return;
    }
    let Some(rt) = st.rt.clone() else {
        return;
    };
    let p = st.palette;
    let (mx, my) = st.mouse_pos;
    let layout = compute_layout(st.fan_mode, st.dropdown_open, st.curve_profiles.len());

    rt.BeginDraw();
    rt.Clear(Some(&p.window_bg));

    let Some(b_text) = brush(&rt, p.text) else {
        let _ = rt.EndDraw(None, None);
        return;
    };
    let Some(b_muted) = brush(&rt, p.text_muted) else {
        let _ = rt.EndDraw(None, None);
        return;
    };
    let Some(b_accent) = brush(&rt, p.accent) else {
        let _ = rt.EndDraw(None, None);
        return;
    };
    let Some(b_accent_soft) = brush(&rt, p.accent_soft) else {
        let _ = rt.EndDraw(None, None);
        return;
    };
    let Some(b_row) = brush(&rt, p.row_bg) else {
        let _ = rt.EndDraw(None, None);
        return;
    };
    let Some(b_row_hv) = brush(&rt, p.row_bg_hover) else {
        let _ = rt.EndDraw(None, None);
        return;
    };
    let Some(b_border) = brush(&rt, p.row_border) else {
        let _ = rt.EndDraw(None, None);
        return;
    };
    let Some(b_win_border) = brush(&rt, p.window_border) else {
        let _ = rt.EndDraw(None, None);
        return;
    };

    let sc = st.dpi_scale;
    let (sw, _) = crisp_stroke(sc);

    // Subtle outer glass border
    let (outer_rr, outer_sw) = Rect::new(0.0, 0.0, FLYOUT_W, layout.total_h).rr_stroke(8.0, sc);
    rt.DrawRoundedRectangle(&outer_rr, &b_win_border, outer_sw, None);

    // 1. Telemetry card
    let tel = layout.telemetry;
    rt.FillRoundedRectangle(&tel.rr(12.0), &b_row);
    let (tel_rr, _) = tel.rr_stroke(12.0, sc);
    rt.DrawRoundedRectangle(&tel_rr, &b_border, sw, None);
    let mid_x = snap_half_px((tel.l + tel.r) * 0.5, sc);
    rt.DrawLine(
        D2D_POINT_2F {
            x: mid_x,
            y: tel.t + 14.0,
        },
        D2D_POINT_2F {
            x: mid_x,
            y: tel.b - 12.0,
        },
        &b_border,
        sw,
        None,
    );

    if st.service_online {
        let (ct, cr, gt, gr) = if let Some(s) = &st.live_state {
            (
                format!("{}°C", s.sensors.cpu_temp_c),
                format!("{} RPM", s.sensors.cpu_rpm),
                format!("{}°C", s.sensors.gpu_temp_c),
                format!("{} RPM", s.sensors.gpu_rpm),
            )
        } else {
            ("--°C".into(), "-- RPM".into(), "--°C".into(), "-- RPM".into())
        };

        // Left: CPU
        draw_text(
            &rt,
            "CPU",
            &st.fonts.small,
            Rect::new(tel.l + 12.0, tel.t + 6.0, mid_x - 8.0, tel.t + 22.0),
            &b_muted,
        );
        draw_text(
            &rt,
            &ct,
            &st.fonts.temp_big,
            Rect::new(tel.l + 12.0, tel.t + 18.0, mid_x - 8.0, tel.t + 46.0),
            &b_text,
        );
        draw_text(
            &rt,
            &cr,
            &st.fonts.small,
            Rect::new(tel.l + 12.0, tel.t + 44.0, mid_x - 8.0, tel.t + 62.0),
            &b_muted,
        );

        // Right: GPU
        draw_text(
            &rt,
            "GPU",
            &st.fonts.small,
            Rect::new(mid_x + 12.0, tel.t + 6.0, tel.r - 12.0, tel.t + 22.0),
            &b_muted,
        );
        draw_text(
            &rt,
            &gt,
            &st.fonts.temp_big,
            Rect::new(mid_x + 12.0, tel.t + 18.0, tel.r - 12.0, tel.t + 46.0),
            &b_text,
        );
        draw_text(
            &rt,
            &gr,
            &st.fonts.small,
            Rect::new(mid_x + 12.0, tel.t + 44.0, tel.r - 12.0, tel.t + 62.0),
            &b_muted,
        );

        // Subtle accent pill badge for active game or cooldown
        if let Some(s) = &st.live_state {
            let badge = if let Some(game) = &s.active_game {
                if s.cooldown_remaining_secs > 0 {
                    Some(format!("{}s", s.cooldown_remaining_secs))
                } else {
                    Some(game.clone())
                }
            } else if s.cooldown_remaining_secs > 0 {
                Some(format!("{}s", s.cooldown_remaining_secs))
            } else {
                None
            };
            if let Some(txt) = badge {
                let display = truncate_label(&txt, 14);
                let bw = (display.len() as f32 * 6.2 + 14.0).clamp(42.0, 112.0);
                let pill = Rect::new(tel.r - 10.0 - bw, tel.t + 6.0, tel.r - 10.0, tel.t + 24.0);
                rt.FillRoundedRectangle(&pill.rr(9.0), &b_accent_soft);
                draw_text(&rt, &display, &st.fonts.small_center, pill, &b_accent);
            }
        }
    } else {
        draw_text(
            &rt,
            "Service offline",
            &st.fonts.body_semi_center,
            tel,
            &b_muted,
        );
    }

    // 2. Mode segmented pill
    draw_segmented(
        &rt,
        &st.fonts,
        layout.mode_track,
        &["Auto", "Curve", "Manual", "Max"],
        st.sp_mode_x.value,
        st.fan_mode.index(),
        mx,
        my,
        &p,
    );

    // 3. Contextual row (Curve or Manual)
    if let (Some(row), Some(drop)) = (layout.curve_card, layout.curve_drop) {
        rt.FillRoundedRectangle(&row.rr(11.0), &b_row);
        let (row_rr, _) = row.rr_stroke(11.0, sc);
        rt.DrawRoundedRectangle(&row_rr, &b_border, sw, None);
        draw_text(
            &rt,
            "Profile",
            &st.fonts.body,
            Rect::new(row.l + 12.0, row.t, drop.l - 8.0, row.b),
            &b_text,
        );

        let drop_bg = if drop.contains(mx, my) {
            p.row_bg_hover
        } else {
            p.dropdown_bg
        };
        if let Some(bg) = brush(&rt, drop_bg) {
            rt.FillRoundedRectangle(&drop.rr(8.0), &bg);
        }
        let (drop_rr, _) = drop.rr_stroke(8.0, sc);
        rt.DrawRoundedRectangle(&drop_rr, &b_border, sw, None);
        let label = profile_display_name(&st.last_curve_profile);
        draw_text(
            &rt,
            &label,
            &st.fonts.body_center,
            Rect::new(drop.l + 6.0, drop.t, drop.r - 20.0, drop.b),
            &b_text,
        );
        let arrow = if st.dropdown_open { "^" } else { "v" };
        draw_text(
            &rt,
            arrow,
            &st.fonts.small_center,
            Rect::new(drop.r - 20.0, drop.t, drop.r - 4.0, drop.b),
            &b_muted,
        );

        if st.dropdown_open {
            if let Some(box_r) = layout.dropdown_box {
                if let Some(bg) = brush(&rt, p.popover_bg) {
                    rt.FillRoundedRectangle(&box_r.rr(10.0), &bg);
                }
                let (box_rr, _) = box_r.rr_stroke(10.0, sc);
                rt.DrawRoundedRectangle(&box_rr, &b_border, sw, None);
                for (i, name) in st.curve_profiles.iter().enumerate() {
                    let ir = dropdown_item_rect(box_r, i);
                    let sel = name.eq_ignore_ascii_case(&st.last_curve_profile);
                    let hv = ir.contains(mx, my);
                    if sel || hv {
                        if let Some(hb) = brush(
                            &rt,
                            if sel { p.accent_soft } else { p.pill_hover },
                        ) {
                            rt.FillRoundedRectangle(&ir.rr(6.0), &hb);
                        }
                    }
                    draw_text(
                        &rt,
                        &profile_display_name(name),
                        if sel {
                            &st.fonts.body_semi
                        } else {
                            &st.fonts.body
                        },
                        Rect::new(ir.l + 10.0, ir.t, ir.r - 8.0, ir.b),
                        if sel { &b_accent } else { &b_text },
                    );
                }
            }
        }
    }

    if let (Some(card), Some(s_cpu), Some(s_gpu)) =
        (layout.manual_card, layout.slider_cpu, layout.slider_gpu)
    {
        rt.FillRoundedRectangle(&card.rr(11.0), &b_row);
        let (card_rr, _) = card.rr_stroke(11.0, sc);
        rt.DrawRoundedRectangle(&card_rr, &b_border, sw, None);

        for (label, track, pct, vis) in [
            ("CPU", s_cpu, st.manual_cpu_pct, st.sp_manual_cpu.value),
            ("GPU", s_gpu, st.manual_gpu_pct, st.sp_manual_gpu.value),
        ] {
            draw_text(
                &rt,
                label,
                &st.fonts.small,
                Rect::new(card.l + 12.0, track.t, track.l - 4.0, track.b),
                &b_text,
            );
            if let Some(tb) = brush(&rt, p.pill_track) {
                rt.FillRoundedRectangle(&track.rr(10.0), &tb);
            }
            let fill_w = (vis.clamp(0.0, 1.0) * track.w()).max(0.0);
            if fill_w > 2.0 {
                let fill = Rect::new(
                    track.l,
                    track.t,
                    track.l + fill_w.max(20.0).min(track.w()),
                    track.b,
                );
                rt.FillRoundedRectangle(&fill.rr(10.0), &b_accent);
            }
            draw_text(
                &rt,
                &format!("{pct}%"),
                &st.fonts.small_right,
                Rect::new(track.r + 4.0, track.t, card.r - 12.0, track.b),
                &b_text,
            );
        }
    }

    // 4. Game Mode row
    let gr = layout.game_row;
    rt.FillRoundedRectangle(&gr.rr(11.0), &b_row);
    let (gr_rr, _) = gr.rr_stroke(11.0, sc);
    rt.DrawRoundedRectangle(&gr_rr, &b_border, sw, None);
    draw_text(
        &rt,
        "Game Mode",
        &st.fonts.body,
        Rect::new(gr.l + 12.0, gr.t + 6.0, layout.game_toggle.l - 10.0, gr.t + 25.0),
        &b_text,
    );
    let game_sub = match st.live_state.as_ref().and_then(|s| s.active_game.as_deref()) {
        Some(exe) => exe.to_string(),
        None => "Auto-switch on game launch".to_string(),
    };
    draw_text(
        &rt,
        &game_sub,
        &st.fonts.small,
        Rect::new(gr.l + 12.0, gr.t + 22.0, layout.game_toggle.l - 10.0, gr.b - 6.0),
        &b_muted,
    );
    draw_toggle(&rt, layout.game_toggle, st.sp_tog_game_mode.value, &p);

    // 5. Footer button
    let fb = layout.footer_btn;
    rt.FillRoundedRectangle(
        &fb.rr(10.0),
        if fb.contains(mx, my) {
            &b_row_hv
        } else {
            &b_row
        },
    );
    let (fb_rr, _) = fb.rr_stroke(10.0, sc);
    rt.DrawRoundedRectangle(&fb_rr, &b_border, sw, None);
    draw_text(
        &rt,
        "Edit Curves & Settings",
        &st.fonts.body_center,
        fb,
        &b_text,
    );

    if rt.EndDraw(None, None).is_err() {
        st.rt = None;
    }
}

fn list_curve_profiles(cfg: &Config) -> Vec<String> {
    let mut out: Vec<String> = cfg
        .profiles
        .keys()
        .map(|k| k.to_ascii_lowercase())
        .filter(|k| k != "auto" && k != "manual" && k != "max")
        .collect();
    out.sort();
    out.dedup();
    if out.is_empty() {
        out.push("gaming".into());
    }
    out
}

fn profile_display_name(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Unknown".into(),
    }
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(2)).collect();
        out.push_str("..");
        out
    }
}

fn default_quiet_curve() -> FanCurve {
    FanCurve {
        points: vec![
            CurvePoint {
                temp_c: 40,
                speed_pct: 20,
            },
            CurvePoint {
                temp_c: 55,
                speed_pct: 32,
            },
            CurvePoint {
                temp_c: 70,
                speed_pct: 52,
            },
            CurvePoint {
                temp_c: 85,
                speed_pct: 80,
            },
        ],
    }
}

fn default_gaming_curve() -> FanCurve {
    FanCurve {
        points: vec![
            CurvePoint {
                temp_c: 40,
                speed_pct: 35,
            },
            CurvePoint {
                temp_c: 55,
                speed_pct: 55,
            },
            CurvePoint {
                temp_c: 70,
                speed_pct: 78,
            },
            CurvePoint {
                temp_c: 82,
                speed_pct: 95,
            },
        ],
    }
}

fn fallback_config() -> Config {
    let mut profiles = BTreeMap::new();
    profiles.insert(
        "auto".into(),
        Profile {
            mode: FanMode::Auto,
            linked: false,
            manual_cpu_pct: None,
            manual_gpu_pct: None,
            cpu_curve: Some(default_quiet_curve()),
            gpu_curve: Some(default_quiet_curve()),
        },
    );
    profiles.insert(
        "quiet".into(),
        Profile {
            mode: FanMode::Custom,
            linked: true,
            manual_cpu_pct: None,
            manual_gpu_pct: None,
            cpu_curve: Some(default_quiet_curve()),
            gpu_curve: Some(default_gaming_curve()),
        },
    );
    profiles.insert(
        "gaming".into(),
        Profile {
            mode: FanMode::Custom,
            linked: false,
            manual_cpu_pct: None,
            manual_gpu_pct: None,
            cpu_curve: Some(default_gaming_curve()),
            gpu_curve: Some(default_gaming_curve()),
        },
    );
    profiles.insert(
        "max".into(),
        Profile {
            mode: FanMode::Max,
            linked: false,
            manual_cpu_pct: None,
            manual_gpu_pct: None,
            cpu_curve: None,
            gpu_curve: None,
        },
    );
    Config {
        ac_profile: "auto".into(),
        battery_profile: "quiet".into(),
        auto_clear_manual_on_game_exit: true,
        hysteresis_c: 2,
        max_ramp_step_pct: 6,
        poll_interval_ms: 1000,
        ui: Default::default(),
        game_detection: Default::default(),
        profiles,
    }
}
