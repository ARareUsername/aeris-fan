use crate::theme::{
    configure_crisp_rt, crisp_stroke, enable_per_monitor_dpi, snap_half_px, snap_px,
    ACCENT_PRESETS, Palette, Rgb, Spring,
};
use fan_core::{
    config_path, BackdropMode, Config, CurvePoint, FanCurve, FanMode, IpcRequest, IpcResponse,
    Profile, ServiceState, ThemeMode,
};
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_END_CLOSED, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_GDI_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmFlush, DwmSetWindowAttribute, DWMWINDOWATTRIBUTE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    GetDC, GetDeviceCaps, GetMonitorInfoW, InvalidateRect, MonitorFromRect, ReleaseDC,
    ScreenToClient, ValidateRect, LOGPIXELSX, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OPENFILENAMEW,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetClientRect,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, IsIconic, KillTimer,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SetCursor, SetForegroundWindow,
    SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    CS_DBLCLKS, GWLP_USERDATA, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT,
    HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, IDC_HAND, MINMAXINFO, MSG, SIZE_MINIMIZED,
    SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SW_MINIMIZE, SW_RESTORE,
    SW_SHOW, WM_APP, WM_CHAR, WM_CLOSE,
    WM_DESTROY, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_PAINT, WM_RBUTTONDOWN, WM_SETCURSOR,
    WM_SETTINGCHANGE, WM_SIZE, WM_TIMER, WNDCLASSW, WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_POPUP,
    WS_VISIBLE,
};

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const WM_APP_ANIM: u32 = WM_APP + 10;
const WM_APP_UPDATE: u32 = WM_APP + 11;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const UI_CLASS_NAME: PCWSTR = w!("AerisFanUiWindow");

const TIMER_REFRESH: usize = 1;
const REFRESH_MS: u32 = 1000;

const DEFAULT_WIN_W: f32 = 780.0;
const DEFAULT_WIN_H: f32 = 560.0;
const MIN_WIN_W: f32 = 680.0;
const MIN_WIN_H: f32 = 520.0;
const HEADER_H: f32 = 54.0;
const RESIZE_BORDER: f32 = 6.0;
const PAD_X: f32 = 20.0;
const SCROLL_STEP: f32 = 36.0;

const MIN_TEMP: f32 = 30.0;
const MAX_TEMP: f32 = 95.0;

const DWMWA_USE_IMMERSIVE_DARK_MODE_ATTR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(20);
const DWMWA_WINDOW_CORNER_PREFERENCE_ATTR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(33);
const DWMWA_SYSTEMBACKDROP_TYPE_ATTR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(38);
const DWMWCP_ROUND: u32 = 2;
const DWMSBT_NONE: u32 = 1;
const DWMSBT_TRANSIENTWINDOW: u32 = 3;
const DWMSBT_TABBEDWINDOW: u32 = 4;

const TAB_LABELS: [&str; 3] = ["Curves", "Games", "Settings"];
const SCALE_CHOICES: [u16; 4] = [100, 110, 125, 140];
const FONTS: [&str; 5] = [
    "Inter",
    "Segoe UI",
    "Segoe UI Variable",
    "Cascadia Mono",
    "JetBrains Mono",
];
const COOLDOWN_CHOICES: [u32; 4] = [0, 30, 45, 60];

const VK_RETURN_CODE: usize = 0x0D;
const VK_ESCAPE_CODE: usize = 0x1B;
const VK_BACK_CODE: usize = 0x08;
const VK_TAB_CODE: usize = 0x09;
const VK_SHIFT_CODE: i32 = 0x10;
const VK_LEFT_CODE: usize = 0x25;
const VK_UP_CODE: usize = 0x26;
const VK_RIGHT_CODE: usize = 0x27;
const VK_DOWN_CODE: usize = 0x28;
const VK_DELETE_CODE: usize = 0x2E;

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
    fn h(self) -> f32 {
        self.b - self.t
    }
    fn cx(self) -> f32 {
        (self.l + self.r) * 0.5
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

struct HeaderLayout {
    tabs_track: Rect,
    telemetry: Rect,
    btn_min: Rect,
    btn_close: Rect,
}

impl HeaderLayout {
    fn compute(win_w: f32) -> Self {
        let tabs_track = Rect::new(16.0, 11.0, 256.0, 43.0);
        let btn_close = Rect::new(win_w - 40.0, 13.0, win_w - 12.0, 41.0);
        let btn_min = Rect::new(win_w - 72.0, 13.0, win_w - 44.0, 41.0);
        let telemetry = Rect::new(tabs_track.r + 12.0, 0.0, btn_min.l - 12.0, HEADER_H);
        Self {
            tabs_track,
            telemetry,
            btn_min,
            btn_close,
        }
    }
}

struct CurvesLayout {
    drop_profile: Rect,
    btn_add: Rect,
    btn_rename: Rect,
    btn_del: Rect,
    sensor_track: Rect,
    linked_check: Rect,
    linked_label: Rect,
    info_center: (f32, f32),
    linked_tip: Rect,
    graph_card: Rect,
    plot: Rect,
    node_temp_dec: Rect,
    node_temp_val: Rect,
    node_temp_inc: Rect,
    node_sep: Rect,
    node_spd_dec: Rect,
    node_spd_val: Rect,
    node_spd_inc: Rect,
    hint_rect: Rect,
    btn_revert: Rect,
    btn_test: Rect,
    btn_save: Rect,
}

impl CurvesLayout {
    fn compute(win_w: f32, win_h: f32, has_node: bool) -> Self {
        let l = PAD_X;
        let r = win_w - PAD_X;
        let ty = HEADER_H + 14.0;
        let tb = ty + 32.0;

        let drop_profile = Rect::new(l, ty, l + 168.0, tb);
        let btn_add = Rect::new(drop_profile.r + 8.0, ty, drop_profile.r + 38.0, tb);
        let btn_rename = Rect::new(btn_add.r + 8.0, ty, btn_add.r + 70.0, tb);
        let btn_del = Rect::new(btn_rename.r + 8.0, ty, btn_rename.r + 64.0, tb);

        let info_center = (r - 10.0, (ty + tb) * 0.5);
        let linked_label = Rect::new(info_center.0 - 122.0, ty, info_center.0 - 10.0, tb);
        let linked_check = Rect::new(linked_label.l - 22.0, ty + 7.0, linked_label.l - 4.0, ty + 25.0);
        let sensor_track = Rect::new(linked_check.l - 104.0, ty, linked_check.l - 12.0, tb);
        let linked_tip = Rect::new((r - 364.0).max(l), tb + 6.0, r, tb + 38.0);

        let by_b = win_h - 16.0;
        let by_t = by_b - 32.0;
        let btn_save = Rect::new(r - 72.0, by_t, r, by_b);
        let btn_test = Rect::new(btn_save.l - 94.0, by_t, btn_save.l - 8.0, by_b);
        let btn_revert = Rect::new(btn_test.l - 72.0, by_t, btn_test.l - 8.0, by_b);

        let st = by_t + 3.0;
        let sb = by_b - 3.0;
        let node_temp_dec = Rect::new(l, st, l + 24.0, sb);
        let node_temp_val = Rect::new(node_temp_dec.r + 2.0, st, node_temp_dec.r + 50.0, sb);
        let node_temp_inc = Rect::new(node_temp_val.r + 2.0, st, node_temp_val.r + 26.0, sb);
        let node_sep = Rect::new(node_temp_inc.r + 2.0, st, node_temp_inc.r + 18.0, sb);
        let node_spd_dec = Rect::new(node_sep.r, st, node_sep.r + 24.0, sb);
        let node_spd_val = Rect::new(node_spd_dec.r + 2.0, st, node_spd_dec.r + 48.0, sb);
        let node_spd_inc = Rect::new(node_spd_val.r + 2.0, st, node_spd_val.r + 26.0, sb);

        let hint_l = if has_node { node_spd_inc.r + 12.0 } else { l };
        let hint_rect = Rect::new(hint_l, by_t, (btn_revert.l - 12.0).max(hint_l), by_b);

        let graph_card = Rect::new(l, tb + 12.0, r, by_t - 12.0);
        let plot = Rect::new(
            graph_card.l + 48.0,
            graph_card.t + 18.0,
            graph_card.r - 20.0,
            graph_card.b - 28.0,
        );

        Self {
            drop_profile,
            btn_add,
            btn_rename,
            btn_del,
            sensor_track,
            linked_check,
            linked_label,
            info_center,
            linked_tip,
            graph_card,
            plot,
            node_temp_dec,
            node_temp_val,
            node_temp_inc,
            node_sep,
            node_spd_dec,
            node_spd_val,
            node_spd_inc,
            hint_rect,
            btn_revert,
            btn_test,
            btn_save,
        }
    }

    fn hit_info(&self, x: f32, y: f32) -> bool {
        let dx = x - self.info_center.0;
        let dy = y - self.info_center.1;
        dx * dx + dy * dy <= 11.0 * 11.0
    }
}

struct GamesLayout {
    group: Rect,
    toggle_game_mode: Rect,
    drop_default_prof: Rect,
    cooldown_track: Rect,
    header_custom: Rect,
    btn_add_running: Rect,
    btn_browse_exe: Rect,
    games_card: Rect,
    header_watch: Rect,
    watch_card: Rect,
    total_h: f32,
}

impl GamesLayout {
    fn compute(win_w: f32, scroll_y: f32, num_games: usize, num_dirs: usize) -> Self {
        let l = PAD_X;
        let r = win_w - PAD_X;
        let inner_r = r - 16.0;
        let top0 = HEADER_H + 16.0 - scroll_y;

        let group = Rect::new(l, top0, r, top0 + 144.0);
        let toggle_game_mode = Rect::new(inner_r - 42.0, top0 + 13.0, inner_r, top0 + 35.0);
        let drop_default_prof = Rect::new(inner_r - 170.0, top0 + 57.0, inner_r, top0 + 87.0);
        let cooldown_track = Rect::new(inner_r - 220.0, top0 + 105.0, inner_r, top0 + 135.0);

        let ch_top = group.b + 16.0;
        let header_custom = Rect::new(l, ch_top, r - 210.0, ch_top + 28.0);
        let btn_browse_exe = Rect::new(r - 94.0, ch_top, r, ch_top + 28.0);
        let btn_add_running = Rect::new(btn_browse_exe.l - 116.0, ch_top, btn_browse_exe.l - 8.0, ch_top + 28.0);

        let gc_top = ch_top + 38.0;
        let games_h = if num_games == 0 {
            64.0
        } else {
            num_games as f32 * 40.0 + (num_games - 1) as f32 * 10.0 + 24.0
        };
        let games_card = Rect::new(l, gc_top, r, gc_top + games_h);

        let wh_top = games_card.b + 16.0;
        let header_watch = Rect::new(l, wh_top, r, wh_top + 22.0);
        let wc_top = wh_top + 28.0;
        let watch_h = if num_dirs == 0 {
            52.0
        } else {
            num_dirs as f32 * 30.0 + (num_dirs - 1) as f32 * 10.0 + 24.0
        };
        let watch_card = Rect::new(l, wc_top, r, wc_top + watch_h);

        let total_h = (watch_card.b + 20.0) - top0;
        Self {
            group,
            toggle_game_mode,
            drop_default_prof,
            cooldown_track,
            header_custom,
            btn_add_running,
            btn_browse_exe,
            games_card,
            header_watch,
            watch_card,
            total_h,
        }
    }

    fn game_row_rects(&self, row_idx: usize) -> (Rect, Rect, Rect) {
        let ry = self.games_card.t + 12.0 + row_idx as f32 * 50.0;
        let del_r = Rect::new(self.games_card.r - 44.0, ry + 5.0, self.games_card.r - 16.0, ry + 35.0);
        let drop_r = Rect::new(del_r.l - 150.0, ry + 5.0, del_r.l - 8.0, ry + 35.0);
        let label_r = Rect::new(self.games_card.l + 16.0, ry, drop_r.l - 12.0, ry + 40.0);
        (label_r, drop_r, del_r)
    }

    fn watch_row_rects(&self, row_idx: usize) -> (Rect, Rect) {
        let ry = self.watch_card.t + 12.0 + row_idx as f32 * 40.0;
        let del_r = Rect::new(self.watch_card.r - 44.0, ry, self.watch_card.r - 16.0, ry + 30.0);
        let label_r = Rect::new(self.watch_card.l + 16.0, ry, del_r.l - 12.0, ry + 30.0);
        (label_r, del_r)
    }
}

struct SettingsLayout {
    h_appear: Rect,
    card_appear: Rect,
    theme_track: Rect,
    glass_track: Rect,
    accent_y: f32,
    accent_last_x: f32,
    scale_track: Rect,
    drop_font: Rect,
    anims_track: Rect,

    h_behavior: Rect,
    card_behavior: Rect,
    drop_ac: Rect,
    drop_bat: Rect,
    toggle_auto_clear: Rect,
    smooth_track: Rect,

    h_startup: Rect,
    card_startup: Rect,
    toggle_autostart: Rect,
    toggle_desktop: Rect,

    h_service: Rect,
    card_service: Rect,
    btn_service: Rect,
    btn_open_cfg: Rect,
    btn_update: Rect,

    total_h: f32,
}

impl SettingsLayout {
    fn compute(win_w: f32, scroll_y: f32) -> Self {
        let l = PAD_X;
        let r = win_w - PAD_X;
        let ir = r - 16.0;
        let row_h = 48.0;
        let top0 = HEADER_H + 16.0 - scroll_y;

        let h_appear = Rect::new(l, top0, r, top0 + 22.0);
        let ca_t = h_appear.b + 6.0;
        let card_appear = Rect::new(l, ca_t, r, ca_t + row_h * 6.0);
        let theme_track = Rect::new(ir - 220.0, ca_t + 9.0, ir, ca_t + 39.0);
        let glass_track = Rect::new(ir - 234.0, ca_t + row_h + 9.0, ir, ca_t + row_h + 39.0);
        let accent_y = ca_t + row_h * 2.0 + row_h * 0.5;
        let accent_last_x = ir - 9.0;
        let scale_track = Rect::new(ir - 228.0, ca_t + row_h * 3.0 + 9.0, ir, ca_t + row_h * 3.0 + 39.0);
        let drop_font = Rect::new(ir - 180.0, ca_t + row_h * 4.0 + 9.0, ir, ca_t + row_h * 4.0 + 39.0);
        let anims_track = Rect::new(ir - 120.0, ca_t + row_h * 5.0 + 9.0, ir, ca_t + row_h * 5.0 + 39.0);

        let hb_t = card_appear.b + 16.0;
        let h_behavior = Rect::new(l, hb_t, r, hb_t + 22.0);
        let cb_t = h_behavior.b + 6.0;
        let card_behavior = Rect::new(l, cb_t, r, cb_t + row_h * 4.0);
        let drop_ac = Rect::new(ir - 170.0, cb_t + 9.0, ir, cb_t + 39.0);
        let drop_bat = Rect::new(ir - 170.0, cb_t + row_h + 9.0, ir, cb_t + row_h + 39.0);
        let toggle_auto_clear = Rect::new(ir - 42.0, cb_t + row_h * 2.0 + 13.0, ir, cb_t + row_h * 2.0 + 35.0);
        let smooth_track = Rect::new(ir - 240.0, cb_t + row_h * 3.0 + 9.0, ir, cb_t + row_h * 3.0 + 39.0);

        let hs_t = card_behavior.b + 16.0;
        let h_startup = Rect::new(l, hs_t, r, hs_t + 22.0);
        let cs_t = h_startup.b + 6.0;
        let card_startup = Rect::new(l, cs_t, r, cs_t + row_h * 2.0);
        let toggle_autostart = Rect::new(ir - 42.0, cs_t + 13.0, ir, cs_t + 35.0);
        let toggle_desktop = Rect::new(ir - 42.0, cs_t + row_h + 13.0, ir, cs_t + row_h + 35.0);

        let hv_t = card_startup.b + 16.0;
        let h_service = Rect::new(l, hv_t, r, hv_t + 22.0);
        let cv_t = h_service.b + 6.0;
        let card_service = Rect::new(l, cv_t, r, cv_t + row_h * 3.0);
        let btn_service = Rect::new(ir - 124.0, cv_t + 9.0, ir, cv_t + 39.0);
        let btn_open_cfg = Rect::new(ir - 134.0, cv_t + row_h + 9.0, ir, cv_t + row_h + 39.0);
        let btn_update = Rect::new(ir - 144.0, cv_t + row_h * 2.0 + 9.0, ir, cv_t + row_h * 2.0 + 39.0);

        let total_h = (card_service.b + 24.0) - top0;
        Self {
            h_appear,
            card_appear,
            theme_track,
            glass_track,
            accent_y,
            accent_last_x,
            scale_track,
            drop_font,
            anims_track,
            h_behavior,
            card_behavior,
            drop_ac,
            drop_bat,
            toggle_auto_clear,
            smooth_track,
            h_startup,
            card_startup,
            toggle_autostart,
            toggle_desktop,
            h_service,
            card_service,
            btn_service,
            btn_open_cfg,
            btn_update,
            total_h,
        }
    }

    fn accent_dot_center(&self, idx: usize) -> (f32, f32) {
        let count = 1 + ACCENT_PRESETS.len();
        let step = 26.0;
        let first_x = self.accent_last_x - (count - 1) as f32 * step;
        (first_x + idx as f32 * step, self.accent_y)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NavTab {
    Curves,
    Games,
    Settings,
}

impl NavTab {
    fn index(self) -> usize {
        match self {
            NavTab::Curves => 0,
            NavTab::Games => 1,
            NavTab::Settings => 2,
        }
    }
    fn from_index(i: usize) -> Self {
        match i {
            1 => NavTab::Games,
            2 => NavTab::Settings,
            _ => NavTab::Curves,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NodeEditField {
    Temp,
    Speed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Cpu,
    Gpu,
}

#[derive(Clone, PartialEq, Eq)]
enum PopoverKind {
    CurveProfile,
    DefaultGameProfile,
    GameOverride(String),
    AcProfile,
    BatteryProfile,
    Font,
    RunningApps,
}

struct PopoverState {
    kind: PopoverKind,
    anchor: Rect,
    items: Vec<String>,
    selected: Option<String>,
    scroll: usize,
}

impl PopoverState {
    fn rect(&self, win_w: f32, win_h: f32) -> Rect {
        let visible = self.items.len().clamp(1, 7);
        let row_h = 28.0;
        let h = visible as f32 * row_h + 8.0;
        let w = self.anchor.w().max(168.0);
        let l = self.anchor.l.min(win_w - 12.0 - w).max(12.0);
        let mut t = self.anchor.b + 4.0;
        if t + h > win_h - 12.0 {
            t = (self.anchor.t - h - 4.0).max(HEADER_H + 4.0);
        }
        Rect::new(l, t, l + w, t + h)
    }

    fn visible_rows(&self) -> usize {
        self.items.len().clamp(1, 7)
    }

    fn item_rect(&self, visible_idx: usize, win_w: f32, win_h: f32) -> Rect {
        let r = self.rect(win_w, win_h);
        let top = r.t + 4.0 + visible_idx as f32 * 28.0;
        Rect::new(r.l + 4.0, top, r.r - 4.0, top + 28.0)
    }
}

struct UiFonts {
    body: IDWriteTextFormat,
    body_center: IDWriteTextFormat,
    body_semi_center: IDWriteTextFormat,
    small: IDWriteTextFormat,
    small_semi: IDWriteTextFormat,
    small_right: IDWriteTextFormat,
    small_center: IDWriteTextFormat,
}

#[derive(Debug, Clone)]
enum UpdateUiState {
    Idle,
    Checking,
    UpToDate,
    Available(crate::updater::ReleaseInfo),
    Updating(String),
    Failed(String),
}

struct UiState {
    hwnd: HWND,
    sys_dpi_scale: f32,
    dpi_scale: f32,
    win_w: f32,
    win_h: f32,
    bounds_saved: bool,
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    rt: Option<ID2D1HwndRenderTarget>,
    fonts: UiFonts,
    palette: Palette,
    wallpaper_accent: D2D1_COLOR_F,

    nav: NavTab,
    service_online: bool,
    config_loaded: bool,
    live_state: Option<ServiceState>,
    config: Config,

    // Curve editor state
    selected_profile: String,
    active_tab: ActiveTab,
    draft_cpu: FanCurve,
    draft_gpu: FanCurve,
    draft_linked: bool,
    curve_dirty: bool,
    renaming: bool,
    rename_buf: String,
    drag_idx: Option<usize>,
    hover_idx: Option<usize>,
    selected_node: Option<usize>,
    node_edit: Option<NodeEditField>,
    node_edit_buf: String,
    linked_info_pinned: bool,

    // Scroll offsets (DIPs)
    games_scroll_y: f32,
    settings_scroll_y: f32,

    // Popover
    popover: Option<PopoverState>,

    // Springs (60fps+ smooth animation)
    sp_nav_x: Spring,
    sp_curve_tab: Spring,
    sp_tog_game_mode: Spring,
    sp_anims: Spring,
    sp_tog_auto_clear: Spring,
    sp_tog_autostart: Spring,
    autostart: bool,
    sp_tog_desktop: Spring,
    desktop_shortcut: bool,
    sp_cooldown: Spring,
    sp_theme: Spring,
    sp_glass: Spring,
    sp_scale: Spring,
    sp_smooth: Spring,
    vblank_sync: Arc<(Mutex<(bool, bool)>, Condvar)>,
    last_anim: Instant,

    // Misc interaction
    mouse_pos: (f32, f32),
    tracking_leave: bool,
    local_test_until: Option<Instant>,
    toast: Option<(String, Instant)>,
    update_state: Arc<Mutex<UpdateUiState>>,
}

unsafe fn compute_initial_window_rect(cfg: &Config, scale: f32) -> (i32, i32, i32, i32, f32, f32) {
    let scr_w = GetSystemMetrics(SM_CXSCREEN).max(800);
    let scr_h = GetSystemMetrics(SM_CYSCREEN).max(600);
    let desired_w_dip = cfg.ui.window_w.map(|v| v as f32).unwrap_or(DEFAULT_WIN_W).max(MIN_WIN_W);
    let desired_h_dip = cfg.ui.window_h.map(|v| v as f32).unwrap_or(DEFAULT_WIN_H).max(MIN_WIN_H);
    let mut pw = (desired_w_dip * scale).round() as i32;
    let mut ph = (desired_h_dip * scale).round() as i32;

    let probe_rc = match (cfg.ui.window_x, cfg.ui.window_y) {
        (Some(x), Some(y)) => RECT {
            left: x,
            top: y,
            right: x + pw,
            bottom: y + ph,
        },
        _ => RECT {
            left: 0,
            top: 0,
            right: scr_w,
            bottom: scr_h,
        },
    };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let work = if GetMonitorInfoW(MonitorFromRect(&probe_rc, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
        mi.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: scr_w,
            bottom: scr_h,
        }
    };

    let work_w = (work.right - work.left).max((MIN_WIN_W * scale).round() as i32);
    let work_h = (work.bottom - work.top).max((MIN_WIN_H * scale).round() as i32);
    pw = pw.clamp((MIN_WIN_W * scale).round() as i32, work_w);
    ph = ph.clamp((MIN_WIN_H * scale).round() as i32, work_h);

    let (x, y) = match (cfg.ui.window_x, cfg.ui.window_y) {
        (Some(sx), Some(sy)) => (
            sx.clamp(work.left, (work.right - pw).max(work.left)),
            sy.clamp(work.top, (work.bottom - ph).max(work.top)),
        ),
        _ => (
            work.left + (work_w - pw) / 2,
            work.top + (work_h - ph) / 2,
        ),
    };
    (x, y, pw, ph, pw as f32 / scale, ph as f32 / scale)
}

unsafe fn persist_window_bounds(st: &mut UiState) {
    if !st.config_loaded || st.bounds_saved || IsIconic(st.hwnd).as_bool() {
        return;
    }
    st.bounds_saved = true;
    let mut rc = RECT::default();
    if GetWindowRect(st.hwnd, &mut rc).is_err() {
        return;
    }
    let w_dip = ((rc.right - rc.left) as f32 / st.dpi_scale).round().max(MIN_WIN_W) as u32;
    let h_dip = ((rc.bottom - rc.top) as f32 / st.dpi_scale).round().max(MIN_WIN_H) as u32;
    let next = (Some(rc.left), Some(rc.top), Some(w_dip), Some(h_dip));
    let prev = (
        st.config.ui.window_x,
        st.config.ui.window_y,
        st.config.ui.window_w,
        st.config.ui.window_h,
    );
    if next != prev {
        st.config.ui.window_x = next.0;
        st.config.ui.window_y = next.1;
        st.config.ui.window_w = next.2;
        st.config.ui.window_h = next.3;
        let _ = crate::ipc::send_request(&IpcRequest::SaveConfig {
            config: st.config.clone(),
        });
    }
}

pub fn run_ui() -> Result<(), String> {
    unsafe {
        if let Ok(existing) = FindWindowW(UI_CLASS_NAME, None) {
            if !existing.0.is_null() {
                let _ = ShowWindow(existing, SW_RESTORE);
                let _ = SetForegroundWindow(existing);
                return Ok(());
            }
        }

        enable_per_monitor_dpi();
        let hinstance = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;

        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(ui_wndproc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: UI_CLASS_NAME,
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
        let mut config_loaded = false;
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
            config_loaded = true;
            cfg
        } else {
            fan_core::config::load_or_default(&config_path()).unwrap_or_else(|_| default_config())
        };

        let scale = sys_scale * config.ui.effective_scale_factor();
        let (x, y, win_px_w, win_px_h, win_w, win_h) = compute_initial_window_rect(&config, scale);

        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            UI_CLASS_NAME,
            w!("aeris-fan"),
            WS_POPUP | WS_VISIBLE | WS_MINIMIZEBOX,
            x,
            y,
            win_px_w,
            win_px_h,
            HWND::default(),
            None,
            hinstance,
            None,
        )
        .map_err(|e| format!("CreateWindowExW: {e}"))?;

        let backdrop = config.ui.effective_backdrop();
        let palette = Palette::from_ui(config.ui.theme, backdrop, &config.ui.accent);
        let wallpaper_accent = Palette::from_ui(config.ui.theme, backdrop, "").accent;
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

        let curve_profiles = list_curve_profiles(&config);
        let active_name = live_state
            .as_ref()
            .map(|s| s.active_profile.to_ascii_lowercase())
            .unwrap_or_default();
        let selected_profile = if curve_profiles.iter().any(|p| p == &active_name) {
            active_name
        } else {
            curve_profiles.first().cloned().unwrap_or_else(|| "gaming".into())
        };
        let (draft_cpu, draft_gpu, draft_linked) = extract_curves(&config, &selected_profile);
        let autostart = crate::service::is_autostart_enabled();
        let desktop_shortcut = crate::service::is_desktop_shortcut_enabled();

        let cd_idx = cooldown_index(config.game_detection.cooldown_secs) as f32;
        let th_idx = theme_index(config.ui.theme) as f32;
        let sm_idx = smooth_index(config.hysteresis_c, config.max_ramp_step_pct) as f32;

        let state = Box::new(UiState {
            hwnd,
            sys_dpi_scale: sys_scale,
            dpi_scale: scale,
            win_w,
            win_h,
            bounds_saved: false,
            d2d,
            dwrite,
            rt: None,
            fonts,
            palette,
            wallpaper_accent,
            nav: NavTab::Curves,
            service_online,
            config_loaded,
            live_state,
            selected_profile,
            active_tab: ActiveTab::Cpu,
            draft_cpu,
            draft_gpu,
            draft_linked,
            curve_dirty: false,
            renaming: false,
            rename_buf: String::new(),
            drag_idx: None,
            hover_idx: None,
            selected_node: None,
            node_edit: None,
            node_edit_buf: String::new(),
            linked_info_pinned: false,
            games_scroll_y: 0.0,
            settings_scroll_y: 0.0,
            popover: None,
            sp_nav_x: Spring::new(0.0),
            sp_curve_tab: Spring::new(0.0),
            sp_tog_game_mode: Spring::new(if config.game_detection.enabled { 1.0 } else { 0.0 }),
            sp_anims: Spring::new(if config.ui.animations { 0.0 } else { 1.0 }),
            sp_tog_auto_clear: Spring::new(if config.auto_clear_manual_on_game_exit { 1.0 } else { 0.0 }),
            sp_tog_autostart: Spring::new(if autostart { 1.0 } else { 0.0 }),
            autostart,
            sp_tog_desktop: Spring::new(if desktop_shortcut { 1.0 } else { 0.0 }),
            desktop_shortcut,
            sp_cooldown: Spring::new(cd_idx),
            sp_theme: Spring::new(th_idx),
            sp_glass: Spring::new(backdrop_index(backdrop) as f32),
            sp_scale: Spring::new(scale_index(config.ui.scale_pct) as f32),
            sp_smooth: Spring::new(sm_idx),
            vblank_sync,
            last_anim: Instant::now(),
            mouse_pos: (-1.0, -1.0),
            tracking_leave: false,
            local_test_until: None,
            toast: None,
            update_state: Arc::new(Mutex::new(UpdateUiState::Idle)),
            config,
        });
        let state_ptr = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);

        let _ = ShowWindow(hwnd, SW_SHOW);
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

unsafe fn create_fonts(dwrite: &IDWriteFactory, family: &str) -> Result<UiFonts, String> {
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

    Ok(UiFonts {
        body: make(12.5, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING)?,
        body_center: make(12.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER)?,
        body_semi_center: make(12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER)?,
        small: make(11.0, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING)?,
        small_semi: make(11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING)?,
        small_right: make(11.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_TRAILING)?,
        small_center: make(11.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER)?,
    })
}

fn ensure_anim(st: &mut UiState) {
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

fn step_animations(st: &mut UiState) {
    let now = Instant::now();
    let dt = now.saturating_duration_since(st.last_anim).as_secs_f32().clamp(0.001, 0.033);
    st.last_anim = now;
    let mut moving = false;
    moving |= st.sp_nav_x.step(dt);
    moving |= st.sp_curve_tab.step(dt);
    moving |= st.sp_tog_game_mode.step(dt);
    moving |= st.sp_anims.step(dt);
    moving |= st.sp_tog_auto_clear.step(dt);
    moving |= st.sp_tog_autostart.step(dt);
    moving |= st.sp_tog_desktop.step(dt);
    moving |= st.sp_cooldown.step(dt);
    moving |= st.sp_theme.step(dt);
    moving |= st.sp_glass.step(dt);
    moving |= st.sp_scale.step(dt);
    moving |= st.sp_smooth.step(dt);

    if !moving {
        let (lock, _cv) = &*st.vblank_sync;
        if let Ok(mut guard) = lock.lock() {
            guard.0 = false;
        }
    }
}

unsafe extern "system" fn ui_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            let scale = if let Some(st) = get_ui(hwnd) {
                st.dpi_scale
            } else {
                let hdc = GetDC(hwnd);
                let dpi = if !hdc.0.is_null() {
                    let d = GetDeviceCaps(hdc, LOGPIXELSX);
                    let _ = ReleaseDC(hwnd, hdc);
                    if d > 0 { d } else { 96 }
                } else {
                    96
                };
                dpi as f32 / 96.0
            };
            mmi.ptMinTrackSize.x = (MIN_WIN_W * scale).round() as i32;
            mmi.ptMinTrackSize.y = (MIN_WIN_H * scale).round() as i32;
            LRESULT(0)
        }
        WM_NCHITTEST => {
            if let Some(st) = get_ui(hwnd) {
                let mut pt = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                let _ = ScreenToClient(hwnd, &mut pt);
                let lx = pt.x as f32 / st.dpi_scale;
                let ly = pt.y as f32 / st.dpi_scale;
                let w = st.win_w;
                let h = st.win_h;
                let b = RESIZE_BORDER;

                let on_l = lx < b;
                let on_r = lx >= w - b;
                let on_t = ly < b;
                let on_b = ly >= h - b;
                if on_t && on_l { return LRESULT(HTTOPLEFT as isize); }
                if on_t && on_r { return LRESULT(HTTOPRIGHT as isize); }
                if on_b && on_l { return LRESULT(HTBOTTOMLEFT as isize); }
                if on_b && on_r { return LRESULT(HTBOTTOMRIGHT as isize); }
                if on_l { return LRESULT(HTLEFT as isize); }
                if on_r { return LRESULT(HTRIGHT as isize); }
                if on_t { return LRESULT(HTTOP as isize); }
                if on_b { return LRESULT(HTBOTTOM as isize); }

                let hdr = HeaderLayout::compute(w);
                if ly >= 0.0
                    && ly <= HEADER_H
                    && st.popover.is_none()
                    && !hdr.tabs_track.contains(lx, ly)
                    && !hdr.btn_min.contains(lx, ly)
                    && !hdr.btn_close.contains(lx, ly)
                {
                    return LRESULT(HTCAPTION as isize);
                }
                return LRESULT(HTCLIENT as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SETTINGCHANGE => {
            if let Some(st) = get_ui(hwnd) {
                let bd = st.config.ui.effective_backdrop();
                st.palette = Palette::from_ui(st.config.ui.theme, bd, &st.config.ui.accent);
                st.wallpaper_accent = Palette::from_ui(st.config.ui.theme, bd, "").accent;
                apply_dwm(hwnd, st.palette.is_dark, bd);
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_SIZE => {
            if let Some(st) = get_ui(hwnd) {
                let w = (lparam.0 & 0xFFFF) as u32;
                let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
                if wparam.0 as u32 != SIZE_MINIMIZED && w > 0 && h > 0 {
                    st.win_w = w as f32 / st.dpi_scale;
                    st.win_h = h as f32 / st.dpi_scale;
                    clamp_scrolls(st);
                    if let Some(rt) = &st.rt {
                        let _ = rt.Resize(&D2D_SIZE_U { width: w, height: h });
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_REFRESH => {
            if let Some(st) = get_ui(hwnd) {
                refresh_state(st);
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_APP_ANIM => {
            if let Some(st) = get_ui(hwnd) {
                step_animations(st);
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_APP_UPDATE => {
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_PAINT => {
            if let Some(st) = get_ui(hwnd) {
                paint(st);
            }
            let _ = ValidateRect(hwnd, None);
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if let Some(st) = get_ui(hwnd) {
                if (lparam.0 & 0xFFFF) as u32 == HTCLIENT as u32 {
                    let (mx, my) = st.mouse_pos;
                    let cur = if is_interactive_at(st, mx, my) { IDC_HAND } else { IDC_ARROW };
                    if let Ok(hcur) = LoadCursorW(None, cur) {
                        SetCursor(hcur);
                        return LRESULT(1);
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEWHEEL => {
            if let Some(st) = get_ui(hwnd) {
                let delta = ((wparam.0 >> 16) as i16) as i32;
                let dir = if delta > 0 { -1.0 } else { 1.0 };
                if let Some(pop) = &mut st.popover {
                    let max_scroll = pop.items.len().saturating_sub(pop.visible_rows());
                    let step = if delta > 0 { -1isize } else { 1isize };
                    pop.scroll = (pop.scroll as isize + step).clamp(0, max_scroll as isize) as usize;
                    let _ = InvalidateRect(hwnd, None, false);
                } else {
                    match st.nav {
                        NavTab::Games => {
                            st.games_scroll_y += dir * SCROLL_STEP;
                            clamp_scrolls(st);
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                        NavTab::Settings => {
                            st.settings_scroll_y += dir * SCROLL_STEP;
                            clamp_scrolls(st);
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                        NavTab::Curves => {}
                    }
                }
            }
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(st) = get_ui(hwnd) {
                if st.renaming {
                    if let Some(ch) = char::from_u32(wparam.0 as u32) {
                        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                            if st.rename_buf.len() < 20 {
                                st.rename_buf.push(ch.to_ascii_lowercase());
                                let _ = InvalidateRect(hwnd, None, false);
                            }
                        }
                    }
                } else if st.popover.is_none()
                    && st.nav == NavTab::Curves
                    && st.selected_node.is_some()
                {
                    if let Some(ch) = char::from_u32(wparam.0 as u32) {
                        if ch.is_ascii_digit() {
                            if st.node_edit.is_none() {
                                st.node_edit = Some(NodeEditField::Speed);
                                st.node_edit_buf.clear();
                            }
                            if st.node_edit_buf.len() < 3 {
                                st.node_edit_buf.push(ch);
                                let _ = InvalidateRect(hwnd, None, false);
                            }
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if let Some(st) = get_ui(hwnd) {
                if st.renaming {
                    match wparam.0 {
                        VK_RETURN_CODE => {
                            commit_rename(st);
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                        VK_ESCAPE_CODE => {
                            st.renaming = false;
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                        VK_BACK_CODE => {
                            st.rename_buf.pop();
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                        _ => {}
                    }
                } else if st.node_edit.is_some() {
                    match wparam.0 {
                        VK_RETURN_CODE => {
                            commit_node_edit(st);
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                        VK_ESCAPE_CODE => {
                            st.node_edit = None;
                            st.node_edit_buf.clear();
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                        VK_BACK_CODE => {
                            st.node_edit_buf.pop();
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                        _ => {}
                    }
                } else if wparam.0 == VK_ESCAPE_CODE {
                    if st.popover.take().is_some() || std::mem::take(&mut st.linked_info_pinned) {
                        let _ = InvalidateRect(hwnd, None, false);
                    } else if st.selected_node.take().is_some() {
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                } else if st.popover.is_none() && st.nav == NavTab::Curves {
                    let shift = GetKeyState(VK_SHIFT_CODE) < 0;
                    let step = if shift { 5 } else { 1 };
                    let count = active_curve(st).points.len();
                    match wparam.0 {
                        VK_TAB_CODE if count > 0 => {
                            let next = match st.selected_node {
                                Some(i) if shift => (i + count - 1) % count,
                                Some(i) => (i + 1) % count,
                                None => 0,
                            };
                            st.selected_node = Some(next);
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                        VK_UP_CODE => {
                            if let Some(idx) = st.selected_node {
                                nudge_node(active_curve_mut(st), idx, 0, step);
                                st.curve_dirty = true;
                                let _ = InvalidateRect(hwnd, None, false);
                            }
                        }
                        VK_DOWN_CODE => {
                            if let Some(idx) = st.selected_node {
                                nudge_node(active_curve_mut(st), idx, 0, -step);
                                st.curve_dirty = true;
                                let _ = InvalidateRect(hwnd, None, false);
                            }
                        }
                        VK_RIGHT_CODE => {
                            if let Some(idx) = st.selected_node {
                                nudge_node(active_curve_mut(st), idx, step, 0);
                                st.curve_dirty = true;
                                let _ = InvalidateRect(hwnd, None, false);
                            }
                        }
                        VK_LEFT_CODE => {
                            if let Some(idx) = st.selected_node {
                                nudge_node(active_curve_mut(st), idx, -step, 0);
                                st.curve_dirty = true;
                                let _ = InvalidateRect(hwnd, None, false);
                            }
                        }
                        VK_DELETE_CODE | VK_BACK_CODE => {
                            if let Some(idx) = st.selected_node {
                                if remove_curve_point(active_curve_mut(st), idx) {
                                    let len = active_curve(st).points.len();
                                    st.selected_node = if len > 0 { Some(idx.min(len - 1)) } else { None };
                                    st.hover_idx = None;
                                    st.curve_dirty = true;
                                    let _ = InvalidateRect(hwnd, None, false);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if let Some(st) = get_ui(hwnd) {
                let (x, y) = unpack_logical(lparam, st.dpi_scale);
                st.mouse_pos = (x, y);
                on_lbutton_down(st, x, y);
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            if let Some(st) = get_ui(hwnd) {
                if st.popover.is_none() && st.nav == NavTab::Curves {
                    let (x, y) = unpack_logical(lparam, st.dpi_scale);
                    let cl = CurvesLayout::compute(st.win_w, st.win_h, st.selected_node.is_some());
                    if cl.plot.contains(x, y) {
                        let (temp, speed) = screen_to_temp_speed(x, y, cl.plot);
                        if let Some(new_idx) = add_curve_point(active_curve_mut(st), temp, speed) {
                            st.selected_node = Some(new_idx);
                            st.node_edit = None;
                            st.curve_dirty = true;
                        }
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if let Some(st) = get_ui(hwnd) {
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
                let (x, y) = unpack_logical(lparam, st.dpi_scale);
                st.mouse_pos = (x, y);
                if let Some(idx) = st.drag_idx {
                    let cl = CurvesLayout::compute(st.win_w, st.win_h, st.selected_node.is_some());
                    let (temp, speed) = screen_to_temp_speed(x, y, cl.plot);
                    clamp_point_drag(active_curve_mut(st), idx, temp, speed);
                    st.curve_dirty = true;
                } else if st.popover.is_none() && st.nav == NavTab::Curves {
                    let cl = CurvesLayout::compute(st.win_w, st.win_h, st.selected_node.is_some());
                    st.hover_idx = hit_test_point(active_curve(st), x, y, cl.plot, 12.0);
                } else {
                    st.hover_idx = None;
                }
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            if let Some(st) = get_ui(hwnd) {
                st.tracking_leave = false;
                st.mouse_pos = (-1.0, -1.0);
                st.hover_idx = None;
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(st) = get_ui(hwnd) {
                if st.drag_idx.take().is_some() {
                    let _ = ReleaseCapture();
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            if let Some(st) = get_ui(hwnd) {
                if st.popover.is_none() && st.nav == NavTab::Curves {
                    let (x, y) = unpack_logical(lparam, st.dpi_scale);
                    let cl = CurvesLayout::compute(st.win_w, st.win_h, st.selected_node.is_some());
                    if let Some(idx) = hit_test_point(active_curve(st), x, y, cl.plot, 12.0) {
                        if remove_curve_point(active_curve_mut(st), idx) {
                            let len = active_curve(st).points.len();
                            st.selected_node = st.selected_node.and_then(|s| {
                                if s == idx {
                                    None
                                } else if s > idx {
                                    Some(s - 1)
                                } else if s < len {
                                    Some(s)
                                } else {
                                    None
                                }
                            });
                            st.node_edit = None;
                            st.hover_idx = None;
                            st.curve_dirty = true;
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Some(st) = get_ui(hwnd) {
                persist_window_bounds(st);
            }
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_REFRESH);
            if let Some(st) = get_ui(hwnd) {
                persist_window_bounds(st);
                let (lock, cv) = &*st.vblank_sync;
                if let Ok(mut guard) = lock.lock() {
                    guard.1 = true;
                    cv.notify_all();
                }
            }
            let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut UiState;
            if !raw.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(raw));
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn get_ui<'a>(hwnd: HWND) -> Option<&'a mut UiState> {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut UiState;
    if raw.is_null() { None } else { Some(&mut *raw) }
}

fn unpack_logical(lparam: LPARAM, scale: f32) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
    (x, y)
}

fn active_curve(st: &UiState) -> &FanCurve {
    if st.draft_linked {
        return &st.draft_cpu;
    }
    match st.active_tab {
        ActiveTab::Cpu => &st.draft_cpu,
        ActiveTab::Gpu => &st.draft_gpu,
    }
}

fn active_curve_mut(st: &mut UiState) -> &mut FanCurve {
    if st.draft_linked {
        return &mut st.draft_cpu;
    }
    match st.active_tab {
        ActiveTab::Cpu => &mut st.draft_cpu,
        ActiveTab::Gpu => &mut st.draft_gpu,
    }
}

fn set_toast(st: &mut UiState, msg: impl Into<String>, secs: u64) {
    st.toast = Some((msg.into(), Instant::now() + Duration::from_secs(secs)));
}

fn effective_test_secs(st: &UiState) -> u32 {
    let daemon = st.live_state.as_ref().map(|s| s.test_preview_remaining_secs).unwrap_or(0);
    let local = st
        .local_test_until
        .and_then(|u| u.checked_duration_since(Instant::now()))
        .map(|d| d.as_secs() as u32 + 1)
        .unwrap_or(0);
    daemon.max(local)
}

fn clamp_scrolls(st: &mut UiState) {
    let vis_h = (st.win_h - HEADER_H - 16.0).max(1.0);
    let games = list_custom_games(&st.config);
    let gl = GamesLayout::compute(st.win_w, 0.0, games.len(), st.config.game_detection.watch_dirs.len());
    let g_max = (gl.total_h - vis_h).max(0.0);
    st.games_scroll_y = st.games_scroll_y.clamp(0.0, g_max);

    let sl = SettingsLayout::compute(st.win_w, 0.0);
    let s_max = (sl.total_h - vis_h).max(0.0);
    st.settings_scroll_y = st.settings_scroll_y.clamp(0.0, s_max);
}

fn commit_node_edit(st: &mut UiState) {
    let Some(field) = st.node_edit.take() else {
        return;
    };
    let parsed = st.node_edit_buf.trim().parse::<u8>().ok();
    st.node_edit_buf.clear();
    let (Some(val), Some(idx)) = (parsed, st.selected_node) else {
        return;
    };
    let curve = active_curve_mut(st);
    if let Some(pt) = curve.points.get(idx).copied() {
        match field {
            NodeEditField::Temp => clamp_point_drag(curve, idx, val, pt.speed_pct),
            NodeEditField::Speed => clamp_point_drag(curve, idx, pt.temp_c, val),
        }
        st.curve_dirty = true;
    }
}

fn nudge_node(curve: &mut FanCurve, idx: usize, dt: i16, ds: i16) {
    if let Some(pt) = curve.points.get(idx).copied() {
        let next_t = (pt.temp_c as i16 + dt).clamp(MIN_TEMP as i16, MAX_TEMP as i16) as u8;
        let next_s = (pt.speed_pct as i16 + ds).clamp(0, 100) as u8;
        clamp_point_drag(curve, idx, next_t, next_s);
    }
}

fn is_interactive_at(st: &UiState, x: f32, y: f32) -> bool {
    if let Some(pop) = &st.popover {
        return pop.rect(st.win_w, st.win_h).contains(x, y);
    }
    let hdr = HeaderLayout::compute(st.win_w);
    if hdr.tabs_track.contains(x, y) || hdr.btn_min.contains(x, y) || hdr.btn_close.contains(x, y) {
        return true;
    }
    if y < HEADER_H {
        return false;
    }
    match st.nav {
        NavTab::Curves => {
            let cl = CurvesLayout::compute(st.win_w, st.win_h, st.selected_node.is_some());
            let inspector_hit = st.selected_node.is_some()
                && (cl.node_temp_dec.contains(x, y)
                    || cl.node_temp_val.contains(x, y)
                    || cl.node_temp_inc.contains(x, y)
                    || cl.node_spd_dec.contains(x, y)
                    || cl.node_spd_val.contains(x, y)
                    || cl.node_spd_inc.contains(x, y));
            cl.drop_profile.contains(x, y)
                || cl.btn_add.contains(x, y)
                || cl.btn_rename.contains(x, y)
                || cl.btn_del.contains(x, y)
                || (!st.draft_linked && cl.sensor_track.contains(x, y))
                || cl.linked_check.contains(x, y)
                || cl.linked_label.contains(x, y)
                || cl.hit_info(x, y)
                || (st.curve_dirty && cl.btn_revert.contains(x, y))
                || cl.btn_test.contains(x, y)
                || cl.btn_save.contains(x, y)
                || inspector_hit
                || hit_test_point(active_curve(st), x, y, cl.plot, 12.0).is_some()
        }
        NavTab::Games => {
            let games = list_custom_games(&st.config);
            let gl = GamesLayout::compute(st.win_w, st.games_scroll_y, games.len(), st.config.game_detection.watch_dirs.len());
            if gl.toggle_game_mode.contains(x, y)
                || gl.drop_default_prof.contains(x, y)
                || gl.cooldown_track.contains(x, y)
                || gl.btn_add_running.contains(x, y)
                || gl.btn_browse_exe.contains(x, y)
            {
                return true;
            }
            for i in 0..games.len() {
                let (_, drop_r, del_r) = gl.game_row_rects(i);
                if drop_r.contains(x, y) || del_r.contains(x, y) {
                    return true;
                }
            }
            for i in 0..st.config.game_detection.watch_dirs.len() {
                let (_, del_r) = gl.watch_row_rects(i);
                if del_r.contains(x, y) {
                    return true;
                }
            }
            false
        }
        NavTab::Settings => {
            let sl = SettingsLayout::compute(st.win_w, st.settings_scroll_y);
            sl.theme_track.contains(x, y)
                || sl.glass_track.contains(x, y)
                || sl.scale_track.contains(x, y)
                || (0..=ACCENT_PRESETS.len()).any(|i| {
                    let (cx, cy) = sl.accent_dot_center(i);
                    let dx = x - cx;
                    let dy = y - cy;
                    dx * dx + dy * dy <= 12.0 * 12.0
                })
                || sl.drop_font.contains(x, y)
                || sl.anims_track.contains(x, y)
                || sl.drop_ac.contains(x, y)
                || sl.drop_bat.contains(x, y)
                || sl.toggle_auto_clear.contains(x, y)
                || sl.smooth_track.contains(x, y)
                || sl.toggle_autostart.contains(x, y)
                || sl.toggle_desktop.contains(x, y)
                || sl.btn_service.contains(x, y)
                || sl.btn_open_cfg.contains(x, y)
                || sl.btn_update.contains(x, y)
        }
    }
}

fn save_config(st: &mut UiState, toast_msg: Option<&str>) {
    match crate::ipc::send_request(&IpcRequest::SaveConfig {
        config: st.config.clone(),
    }) {
        Ok(IpcResponse::Ok { .. }) => {
            st.config_loaded = true;
            if let Some(m) = toast_msg {
                set_toast(st, m, 2);
            }
        }
        Ok(IpcResponse::Error { message }) => set_toast(st, format!("Error: {message}"), 4),
        Err(e) => set_toast(st, format!("Offline: {e}"), 4),
    }
}

fn refresh_state(st: &mut UiState) {
    let now = Instant::now();
    if let Some(until) = st.local_test_until {
        if now >= until {
            st.local_test_until = None;
        }
    }
    if let Some((_, until)) = &st.toast {
        if now >= *until {
            st.toast = None;
        }
    }
    match crate::ipc::send_request(&IpcRequest::GetState) {
        Ok(IpcResponse::Ok {
            state: Some(s), ..
        }) => {
            st.service_online = true;
            if s.test_preview_remaining_secs > 0 {
                st.local_test_until = None;
            }
            st.live_state = Some(s);
        }
        _ => {
            st.service_online = false;
            st.live_state = None;
        }
    }
}

unsafe fn load_curve_profile(st: &mut UiState, name: &str) {
    let lower = name.to_ascii_lowercase();
    st.selected_profile = lower.clone();
    let (c, g, l) = extract_curves(&st.config, &lower);
    st.draft_cpu = c;
    st.draft_gpu = g;
    st.draft_linked = l;
    if l {
        st.active_tab = ActiveTab::Cpu;
        st.sp_curve_tab.set_target(0.0, false);
    }
    st.curve_dirty = false;
    st.selected_node = None;
    st.node_edit = None;
    st.node_edit_buf.clear();
    if st.service_online {
        let _ = crate::ipc::send_request(&IpcRequest::SetProfile {
            name: lower,
            manual: true,
        });
        refresh_state(st);
    }
}

fn commit_rename(st: &mut UiState) {
    st.renaming = false;
    let new_name = st.rename_buf.trim().to_ascii_lowercase();
    if new_name.is_empty()
        || new_name == "auto"
        || new_name == "manual"
        || new_name == st.selected_profile
    {
        return;
    }
    if st.config.profiles.contains_key(&new_name) {
        set_toast(st, "Name already exists", 2);
        return;
    }
    if let Some(prof) = st.config.profiles.remove(&st.selected_profile) {
        let old = st.selected_profile.clone();
        st.config.profiles.insert(new_name.clone(), prof);
        if st.config.ac_profile.eq_ignore_ascii_case(&old) {
            st.config.ac_profile = new_name.clone();
        }
        if st.config.battery_profile.eq_ignore_ascii_case(&old) {
            st.config.battery_profile = new_name.clone();
        }
        if st.config.game_detection.default_profile.eq_ignore_ascii_case(&old) {
            st.config.game_detection.default_profile = new_name.clone();
        }
        for v in st.config.game_detection.overrides.values_mut() {
            if v.eq_ignore_ascii_case(&old) {
                *v = new_name.clone();
            }
        }
        st.selected_profile = new_name.clone();
        save_config(st, Some("Profile renamed"));
        if st.service_online {
            let _ = crate::ipc::send_request(&IpcRequest::SetProfile {
                name: new_name,
                manual: true,
            });
        }
    }
}

unsafe fn on_lbutton_down(st: &mut UiState, x: f32, y: f32) {
    // 1. Active popover captures clicks first.
    if let Some(pop) = st.popover.take() {
        let pr = pop.rect(st.win_w, st.win_h);
        if pr.contains(x, y) {
            let visible = pop.visible_rows();
            for i in 0..visible {
                if pop.item_rect(i, st.win_w, st.win_h).contains(x, y) {
                    if let Some(item) = pop.items.get(pop.scroll + i) {
                        apply_popover_choice(st, pop.kind, item.clone());
                    }
                    return;
                }
            }
            st.popover = Some(pop);
            return;
        }
        return;
    }

    let cl = CurvesLayout::compute(st.win_w, st.win_h, st.selected_node.is_some());
    if st.renaming && !cl.drop_profile.contains(x, y) {
        commit_rename(st);
    }

    let hdr = HeaderLayout::compute(st.win_w);
    if hdr.btn_close.contains(x, y) {
        persist_window_bounds(st);
        let _ = DestroyWindow(st.hwnd);
        return;
    }
    if hdr.btn_min.contains(x, y) {
        let _ = ShowWindow(st.hwnd, SW_MINIMIZE);
        return;
    }
    for i in 0..TAB_LABELS.len() {
        if seg_item_rect(hdr.tabs_track, TAB_LABELS.len(), i).contains(x, y) {
            st.nav = NavTab::from_index(i);
            st.sp_nav_x.set_target(i as f32, st.config.ui.animations);
            ensure_anim(st);
            clamp_scrolls(st);
            return;
        }
    }
    if y < HEADER_H {
        return;
    }

    match st.nav {
        NavTab::Curves => click_curves(st, x, y),
        NavTab::Games => click_games(st, x, y),
        NavTab::Settings => click_settings(st, x, y),
    }
}

unsafe fn apply_popover_choice(st: &mut UiState, kind: PopoverKind, choice: String) {
    match kind {
        PopoverKind::CurveProfile => load_curve_profile(st, &choice),
        PopoverKind::DefaultGameProfile => {
            st.config.game_detection.default_profile = choice.to_ascii_lowercase();
            save_config(st, Some("Saved"));
        }
        PopoverKind::GameOverride(exe) => {
            if choice.eq_ignore_ascii_case("default") {
                st.config.game_detection.overrides.remove(&exe);
            } else {
                st.config.game_detection.overrides.insert(exe, choice.to_ascii_lowercase());
            }
            save_config(st, Some("Saved"));
        }
        PopoverKind::AcProfile => {
            st.config.ac_profile = choice.to_ascii_lowercase();
            save_config(st, Some("Saved"));
        }
        PopoverKind::BatteryProfile => {
            st.config.battery_profile = choice.to_ascii_lowercase();
            save_config(st, Some("Saved"));
        }
        PopoverKind::Font => {
            st.config.ui.font = choice.clone();
            if let Ok(new_fonts) = create_fonts(&st.dwrite, &choice) {
                st.fonts = new_fonts;
            }
            save_config(st, Some("Font updated"));
        }
        PopoverKind::RunningApps => {
            if choice.starts_with('(') {
                return;
            }
            let exe = choice.to_ascii_lowercase();
            if !st.config.game_detection.allowlist.iter().any(|e| e.eq_ignore_ascii_case(&exe)) {
                st.config.game_detection.allowlist.push(exe);
                save_config(st, Some("Game added"));
                clamp_scrolls(st);
            }
        }
    }
}

unsafe fn click_curves(st: &mut UiState, x: f32, y: f32) {
    let cl = CurvesLayout::compute(st.win_w, st.win_h, st.selected_node.is_some());

    if cl.drop_profile.contains(x, y) {
        let items = list_curve_profiles(&st.config);
        st.popover = Some(PopoverState {
            kind: PopoverKind::CurveProfile,
            anchor: cl.drop_profile,
            selected: Some(st.selected_profile.clone()),
            items,
            scroll: 0,
        });
        return;
    }
    if cl.btn_add.contains(x, y) {
        let mut n = 1;
        let new_name = loop {
            let cand = format!("custom{n}");
            if !st.config.profiles.contains_key(&cand) {
                break cand;
            }
            n += 1;
        };
        st.config.profiles.insert(
            new_name.clone(),
            Profile {
                mode: FanMode::Custom,
                linked: st.draft_linked,
                manual_cpu_pct: None,
                manual_gpu_pct: None,
                cpu_curve: Some(st.draft_cpu.clone()),
                gpu_curve: Some(st.draft_gpu.clone()),
            },
        );
        st.selected_profile = new_name.clone();
        st.renaming = true;
        st.rename_buf = new_name;
        save_config(st, Some("Created profile. Type name & Enter"));
        return;
    }
    if cl.btn_rename.contains(x, y) {
        st.renaming = true;
        st.rename_buf = st.selected_profile.clone();
        return;
    }
    if cl.btn_del.contains(x, y) {
        let profiles = list_curve_profiles(&st.config);
        if profiles.len() > 1 {
            st.config.profiles.remove(&st.selected_profile);
            let next = list_curve_profiles(&st.config)
                .first()
                .cloned()
                .unwrap_or_else(|| "gaming".into());
            save_config(st, Some("Profile deleted"));
            load_curve_profile(st, &next);
        } else {
            set_toast(st, "Keep at least one profile", 2);
        }
        return;
    }
    if !st.draft_linked {
        if seg_item_rect(cl.sensor_track, 2, 0).contains(x, y) {
            st.active_tab = ActiveTab::Cpu;
            st.selected_node = None;
            st.node_edit = None;
            st.sp_curve_tab.set_target(0.0, st.config.ui.animations);
            ensure_anim(st);
            return;
        }
        if seg_item_rect(cl.sensor_track, 2, 1).contains(x, y) {
            st.active_tab = ActiveTab::Gpu;
            st.selected_node = None;
            st.node_edit = None;
            st.sp_curve_tab.set_target(1.0, st.config.ui.animations);
            ensure_anim(st);
            return;
        }
    }
    if cl.linked_check.contains(x, y) || cl.linked_label.contains(x, y) {
        st.draft_linked = !st.draft_linked;
        if st.draft_linked {
            st.active_tab = ActiveTab::Cpu;
            st.sp_curve_tab.set_target(0.0, false);
        }
        st.selected_node = None;
        st.node_edit = None;
        st.curve_dirty = true;
        return;
    }
    if cl.hit_info(x, y) {
        st.linked_info_pinned = !st.linked_info_pinned;
        return;
    }
    st.linked_info_pinned = false;

    if let Some(idx) = st.selected_node {
        if cl.node_temp_dec.contains(x, y) {
            nudge_node(active_curve_mut(st), idx, -1, 0);
            st.curve_dirty = true;
            return;
        }
        if cl.node_temp_inc.contains(x, y) {
            nudge_node(active_curve_mut(st), idx, 1, 0);
            st.curve_dirty = true;
            return;
        }
        if cl.node_spd_dec.contains(x, y) {
            nudge_node(active_curve_mut(st), idx, 0, -1);
            st.curve_dirty = true;
            return;
        }
        if cl.node_spd_inc.contains(x, y) {
            nudge_node(active_curve_mut(st), idx, 0, 1);
            st.curve_dirty = true;
            return;
        }
        if cl.node_temp_val.contains(x, y) {
            st.node_edit = Some(NodeEditField::Temp);
            st.node_edit_buf.clear();
            return;
        }
        if cl.node_spd_val.contains(x, y) {
            st.node_edit = Some(NodeEditField::Speed);
            st.node_edit_buf.clear();
            return;
        }
    }

    if let Some(idx) = hit_test_point(active_curve(st), x, y, cl.plot, 12.0) {
        st.selected_node = Some(idx);
        st.node_edit = None;
        st.node_edit_buf.clear();
        st.drag_idx = Some(idx);
        let _ = SetCapture(st.hwnd);
        return;
    }
    if st.node_edit.is_some() {
        commit_node_edit(st);
    }
    if cl.plot.contains(x, y) {
        st.selected_node = None;
        return;
    }
    if st.curve_dirty && cl.btn_revert.contains(x, y) {
        load_curve_profile(st, &st.selected_profile.clone());
        set_toast(st, "Reverted", 2);
        return;
    }
    if cl.btn_test.contains(x, y) {
        if effective_test_secs(st) > 0 {
            let _ = crate::ipc::send_request(&IpcRequest::StopTestCurve);
            st.local_test_until = None;
            set_toast(st, "Test stopped", 2);
        } else {
            match crate::ipc::send_request(&IpcRequest::TestCurve {
                cpu_curve: st.draft_cpu.clone(),
                gpu_curve: st.draft_gpu.clone(),
                linked: st.draft_linked,
                duration_secs: 15,
            }) {
                Ok(IpcResponse::Ok { .. }) => {
                    st.local_test_until = Some(Instant::now() + Duration::from_secs(15));
                    set_toast(st, "Testing curve (15s)...", 3);
                }
                Ok(IpcResponse::Error { message }) => set_toast(st, format!("Error: {message}"), 4),
                Err(e) => set_toast(st, format!("Offline: {e}"), 4),
            }
        }
        refresh_state(st);
        return;
    }
    if cl.btn_save.contains(x, y) {
        let target = st.selected_profile.clone();
        let prof = st.config.profiles.entry(target.clone()).or_insert_with(|| Profile {
            mode: FanMode::Custom,
            linked: st.draft_linked,
            manual_cpu_pct: None,
            manual_gpu_pct: None,
            cpu_curve: None,
            gpu_curve: None,
        });
        prof.mode = FanMode::Custom;
        prof.linked = st.draft_linked;
        prof.manual_cpu_pct = None;
        prof.manual_gpu_pct = None;
        prof.cpu_curve = Some(st.draft_cpu.clone());
        prof.gpu_curve = Some(st.draft_gpu.clone());
        st.curve_dirty = false;
        save_config(st, Some("Saved!"));
        if st.service_online {
            let _ = crate::ipc::send_request(&IpcRequest::SetProfile {
                name: target,
                manual: true,
            });
        }
    }
}

unsafe fn click_games(st: &mut UiState, x: f32, y: f32) {
    let games = list_custom_games(&st.config);
    let gl = GamesLayout::compute(st.win_w, st.games_scroll_y, games.len(), st.config.game_detection.watch_dirs.len());

    if gl.toggle_game_mode.contains(x, y) {
        st.config.game_detection.enabled = !st.config.game_detection.enabled;
        st.sp_tog_game_mode.set_target(if st.config.game_detection.enabled { 1.0 } else { 0.0 }, st.config.ui.animations);
        ensure_anim(st);
        save_config(st, None);
        return;
    }
    if gl.drop_default_prof.contains(x, y) {
        st.popover = Some(PopoverState {
            kind: PopoverKind::DefaultGameProfile,
            anchor: gl.drop_default_prof,
            selected: Some(st.config.game_detection.default_profile.to_ascii_lowercase()),
            items: list_all_profiles(&st.config),
            scroll: 0,
        });
        return;
    }
    for (i, secs) in COOLDOWN_CHOICES.iter().enumerate() {
        if seg_item_rect(gl.cooldown_track, COOLDOWN_CHOICES.len(), i).contains(x, y) {
            st.config.game_detection.cooldown_secs = *secs;
            st.sp_cooldown.set_target(i as f32, st.config.ui.animations);
            ensure_anim(st);
            save_config(st, None);
            return;
        }
    }
    if gl.btn_add_running.contains(x, y) {
        let apps = list_running_exes();
        st.popover = Some(PopoverState {
            kind: PopoverKind::RunningApps,
            anchor: gl.btn_add_running,
            selected: None,
            items: if apps.is_empty() { vec!["(no apps found)".into()] } else { apps },
            scroll: 0,
        });
        return;
    }
    if gl.btn_browse_exe.contains(x, y) {
        if let Some(exe) = browse_exe(st.hwnd) {
            let lower = exe.to_ascii_lowercase();
            if !st.config.game_detection.allowlist.iter().any(|e| e.eq_ignore_ascii_case(&lower)) {
                st.config.game_detection.allowlist.push(lower);
                save_config(st, Some("Game added"));
                clamp_scrolls(st);
            }
        }
        return;
    }

    for (i, exe) in games.iter().enumerate() {
        let (_, drop_r, del_r) = gl.game_row_rects(i);
        if drop_r.contains(x, y) {
            let mut items = vec!["default".into()];
            items.extend(list_all_profiles(&st.config));
            let sel = st.config.game_detection.overrides.get(exe).cloned().unwrap_or_else(|| "default".into());
            st.popover = Some(PopoverState {
                kind: PopoverKind::GameOverride(exe.clone()),
                anchor: drop_r,
                selected: Some(sel),
                items,
                scroll: 0,
            });
            return;
        }
        if del_r.contains(x, y) {
            st.config.game_detection.allowlist.retain(|e| !e.eq_ignore_ascii_case(exe));
            st.config.game_detection.overrides.remove(exe);
            save_config(st, Some("Removed"));
            clamp_scrolls(st);
            return;
        }
    }

    for i in 0..st.config.game_detection.watch_dirs.len() {
        let (_, del_r) = gl.watch_row_rects(i);
        if del_r.contains(x, y) {
            st.config.game_detection.watch_dirs.remove(i);
            save_config(st, Some("Folder removed"));
            clamp_scrolls(st);
            return;
        }
    }
}

unsafe fn click_settings(st: &mut UiState, x: f32, y: f32) {
    let sl = SettingsLayout::compute(st.win_w, st.settings_scroll_y);

    for i in 0..3 {
        if seg_item_rect(sl.theme_track, 3, i).contains(x, y) {
            let mode = match i {
                0 => ThemeMode::Dark,
                1 => ThemeMode::Light,
                _ => ThemeMode::System,
            };
            st.config.ui.theme = mode;
            st.sp_theme.set_target(i as f32, st.config.ui.animations);
            ensure_anim(st);
            let bd = st.config.ui.effective_backdrop();
            st.palette = Palette::from_ui(mode, bd, &st.config.ui.accent);
            st.wallpaper_accent = Palette::from_ui(mode, bd, "").accent;
            apply_dwm(st.hwnd, st.palette.is_dark, bd);
            save_config(st, None);
            return;
        }
    }
    for i in 0..3 {
        if seg_item_rect(sl.glass_track, 3, i).contains(x, y) {
            let mode = match i {
                0 => BackdropMode::Live,
                1 => BackdropMode::Wallpaper,
                _ => BackdropMode::Solid,
            };
            st.config.ui.backdrop = Some(mode);
            st.config.ui.glass = mode != BackdropMode::Solid;
            st.sp_glass.set_target(i as f32, st.config.ui.animations);
            ensure_anim(st);
            st.palette = Palette::from_ui(st.config.ui.theme, mode, &st.config.ui.accent);
            apply_dwm(st.hwnd, st.palette.is_dark, mode);
            save_config(st, None);
            return;
        }
    }
    for i in 0..=ACCENT_PRESETS.len() {
        let (cx, cy) = sl.accent_dot_center(i);
        let dx = x - cx;
        let dy = y - cy;
        if dx * dx + dy * dy <= 12.0 * 12.0 {
            let hex = if i == 0 { "" } else { ACCENT_PRESETS[i - 1].0 };
            st.config.ui.accent = hex.to_string();
            let bd = st.config.ui.effective_backdrop();
            st.palette = Palette::from_ui(st.config.ui.theme, bd, hex);
            save_config(st, None);
            return;
        }
    }
    for (i, &pct) in SCALE_CHOICES.iter().enumerate() {
        if seg_item_rect(sl.scale_track, SCALE_CHOICES.len(), i).contains(x, y) {
            st.config.ui.scale_pct = pct;
            st.sp_scale.set_target(i as f32, st.config.ui.animations);
            ensure_anim(st);
            let new_scale = st.sys_dpi_scale * st.config.ui.effective_scale_factor();
            st.dpi_scale = new_scale;
            if let Some(rt) = &st.rt {
                rt.SetDpi(new_scale * 96.0, new_scale * 96.0);
                configure_crisp_rt(rt, &st.dwrite, new_scale);
            }
            let px_w = (st.win_w * new_scale).round().max(MIN_WIN_W * new_scale) as i32;
            let px_h = (st.win_h * new_scale).round().max(MIN_WIN_H * new_scale) as i32;
            let _ = SetWindowPos(
                st.hwnd,
                None,
                0,
                0,
                px_w,
                px_h,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            save_config(st, None);
            return;
        }
    }
    if sl.drop_font.contains(x, y) {
        st.popover = Some(PopoverState {
            kind: PopoverKind::Font,
            anchor: sl.drop_font,
            selected: Some(st.config.ui.font.clone()),
            items: FONTS.iter().map(|s| (*s).to_string()).collect(),
            scroll: 0,
        });
        return;
    }
    for i in 0..2 {
        if seg_item_rect(sl.anims_track, 2, i).contains(x, y) {
            let on = i == 0;
            st.config.ui.animations = on;
            st.sp_anims.set_target(i as f32, on);
            ensure_anim(st);
            save_config(st, None);
            return;
        }
    }
    if sl.drop_ac.contains(x, y) {
        st.popover = Some(PopoverState {
            kind: PopoverKind::AcProfile,
            anchor: sl.drop_ac,
            selected: Some(st.config.ac_profile.to_ascii_lowercase()),
            items: list_all_profiles(&st.config),
            scroll: 0,
        });
        return;
    }
    if sl.drop_bat.contains(x, y) {
        st.popover = Some(PopoverState {
            kind: PopoverKind::BatteryProfile,
            anchor: sl.drop_bat,
            selected: Some(st.config.battery_profile.to_ascii_lowercase()),
            items: list_all_profiles(&st.config),
            scroll: 0,
        });
        return;
    }
    if sl.toggle_auto_clear.contains(x, y) {
        let enabled = !st.config.auto_clear_manual_on_game_exit;
        st.config.auto_clear_manual_on_game_exit = enabled;
        st.sp_tog_auto_clear.set_target(if enabled { 1.0 } else { 0.0 }, st.config.ui.animations);
        ensure_anim(st);
        let _ = crate::ipc::send_request(&IpcRequest::SetAutoClearManual { enabled });
        save_config(st, None);
        return;
    }
    for i in 0..3 {
        if seg_item_rect(sl.smooth_track, 3, i).contains(x, y) {
            let (h, step) = match i {
                0 => (3, 4),
                1 => (2, 6),
                _ => (0, 0),
            };
            st.config.hysteresis_c = h;
            st.config.max_ramp_step_pct = step;
            st.sp_smooth.set_target(i as f32, st.config.ui.animations);
            ensure_anim(st);
            save_config(st, Some("Saved"));
            return;
        }
    }
    if sl.toggle_autostart.contains(x, y) {
        let next = !st.autostart;
        match crate::service::set_autostart(next) {
            Ok(()) => {
                st.autostart = next;
                st.sp_tog_autostart.set_target(if next { 1.0 } else { 0.0 }, st.config.ui.animations);
                ensure_anim(st);
            }
            Err(e) => set_toast(st, format!("Autostart error: {e}"), 4),
        }
        return;
    }
    if sl.toggle_desktop.contains(x, y) {
        let next = !st.desktop_shortcut;
        match crate::service::set_desktop_shortcut(next) {
            Ok(()) => {
                st.desktop_shortcut = next;
                st.sp_tog_desktop.set_target(if next { 1.0 } else { 0.0 }, st.config.ui.animations);
                ensure_anim(st);
            }
            Err(e) => set_toast(st, format!("Shortcut error: {e}"), 4),
        }
        return;
    }
    if sl.btn_service.contains(x, y) {
        let action = if st.service_online { "uninstall" } else { "install" };
        let msg = if st.service_online { "Uninstalling service..." } else { "Installing service..." };
        match crate::service::trigger_elevated_action(action) {
            Ok(()) => set_toast(st, msg, 4),
            Err(e) => set_toast(st, format!("Error: {e}"), 4),
        }
        return;
    }
    if sl.btn_open_cfg.contains(x, y) {
        let path = config_path();
        let _ = Command::new("notepad.exe")
            .arg(path)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
        return;
    }
    if sl.btn_update.contains(x, y) {
        let cur = st
            .update_state
            .lock()
            .map(|g| g.clone())
            .unwrap_or(UpdateUiState::Idle);
        let hwnd_raw = st.hwnd.0 as isize;
        let state_arc = Arc::clone(&st.update_state);
        match cur {
            UpdateUiState::Idle | UpdateUiState::UpToDate | UpdateUiState::Failed(_) => {
                if let Ok(mut g) = state_arc.lock() {
                    *g = UpdateUiState::Checking;
                }
                std::thread::spawn(move || {
                    let next = match crate::updater::check_latest() {
                        Ok(crate::updater::UpdateCheck::UpToDate) => UpdateUiState::UpToDate,
                        Ok(crate::updater::UpdateCheck::Available(rel)) => {
                            UpdateUiState::Available(rel)
                        }
                        Err(e) => UpdateUiState::Failed(e),
                    };
                    if let Ok(mut g) = state_arc.lock() {
                        *g = next;
                    }
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_raw as _),
                            WM_APP_UPDATE,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                });
            }
            UpdateUiState::Available(rel) => {
                if let Ok(mut g) = state_arc.lock() {
                    *g = UpdateUiState::Updating(rel.tag.clone());
                }
                std::thread::spawn(move || {
                    match crate::updater::download_and_install(&rel) {
                        Ok(()) => {
                            crate::updater::relaunch_user_apps();
                            unsafe {
                                let _ = PostMessageW(
                                    HWND(hwnd_raw as _),
                                    WM_CLOSE,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                        }
                        Err(e) => {
                            if let Ok(mut g) = state_arc.lock() {
                                *g = UpdateUiState::Failed(e);
                            }
                            unsafe {
                                let _ = PostMessageW(
                                    HWND(hwnd_raw as _),
                                    WM_APP_UPDATE,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                        }
                    }
                });
            }
            UpdateUiState::Checking | UpdateUiState::Updating(_) => {}
        }
    }
}

unsafe fn ensure_rt(st: &mut UiState) -> Result<(), String> {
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

#[inline]
unsafe fn rt_scale(rt: &ID2D1HwndRenderTarget) -> f32 {
    let mut dx = 96.0;
    let mut dy = 96.0;
    rt.GetDpi(&mut dx, &mut dy);
    (dx / 96.0).max(1.0)
}

#[inline]
unsafe fn stroke_rr(
    rt: &ID2D1HwndRenderTarget,
    rect: Rect,
    radius: f32,
    b: &ID2D1SolidColorBrush,
) {
    let (rr, sw) = rect.rr_stroke(radius, rt_scale(rt));
    rt.DrawRoundedRectangle(&rr, b, sw, None);
}

#[inline]
unsafe fn stroke_hline(
    rt: &ID2D1HwndRenderTarget,
    x1: f32,
    x2: f32,
    y: f32,
    b: &ID2D1SolidColorBrush,
) {
    let sc = rt_scale(rt);
    let (sw, _) = crisp_stroke(sc);
    let sy = snap_half_px(y, sc);
    rt.DrawLine(D2D_POINT_2F { x: x1, y: sy }, D2D_POINT_2F { x: x2, y: sy }, b, sw, None);
}

#[inline]
unsafe fn stroke_vline(
    rt: &ID2D1HwndRenderTarget,
    x: f32,
    y1: f32,
    y2: f32,
    b: &ID2D1SolidColorBrush,
) {
    let sc = rt_scale(rt);
    let (sw, _) = crisp_stroke(sc);
    let sx = snap_half_px(x, sc);
    rt.DrawLine(D2D_POINT_2F { x: sx, y: y1 }, D2D_POINT_2F { x: sx, y: y2 }, b, sw, None);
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
        D2D1_COLOR_F { r: 0.92, g: 0.92, b: 0.92, a: 0.90 }
    } else {
        D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.98 }
    };
    if let Some(kb) = brush(rt, thumb_col) {
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: kx, y: rect.cy() },
                radiusX: 8.0,
                radiusY: 8.0,
            },
            &kb,
        );
    }
}

unsafe fn draw_checkbox(rt: &ID2D1HwndRenderTarget, rect: Rect, checked: bool, p: &Palette) {
    if checked {
        if let Some(ab) = brush(rt, p.accent) {
            rt.FillRoundedRectangle(&rect.rr(5.0), &ab);
        }
        let check_col = D2D1_COLOR_F { r: 0.08, g: 0.07, b: 0.06, a: 1.0 };
        if let Some(cb) = brush(rt, check_col) {
            rt.DrawLine(
                D2D_POINT_2F { x: rect.l + 4.2, y: rect.cy() + 0.5 },
                D2D_POINT_2F { x: rect.l + 7.4, y: rect.b - 4.8 },
                &cb,
                1.9,
                None,
            );
            rt.DrawLine(
                D2D_POINT_2F { x: rect.l + 7.4, y: rect.b - 4.8 },
                D2D_POINT_2F { x: rect.r - 3.8, y: rect.t + 4.8 },
                &cb,
                1.9,
                None,
            );
        }
    } else {
        if let Some(bg) = brush(rt, p.dropdown_bg) {
            rt.FillRoundedRectangle(&rect.rr(5.0), &bg);
        }
        if let Some(br) = brush(rt, p.row_border) {
            stroke_rr(rt, rect, 5.0, &br);
        }
    }
}

unsafe fn draw_segmented(
    rt: &ID2D1HwndRenderTarget,
    fonts: &UiFonts,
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
        stroke_rr(rt, track, 10.0, &br);
    }
    let pad = 3.0;
    let w = (track.w() - pad * 2.0) / labels.len().max(1) as f32;
    let raw_l = track.l + pad + spring_pos * w;
    let raw_r = raw_l + w;
    // Clamp sliding pill inside track bounds so underdamped spring overshoot never pokes out.
    let ind_l = raw_l.max(track.l + pad);
    let ind_r = raw_r.min(track.r - pad).max(ind_l + 4.0);
    let ind = Rect::new(ind_l, track.t + pad, ind_r, track.b - pad);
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
            let fmt = if i == active_idx { &fonts.body_semi_center } else { &fonts.body_center };
            let col = if i == active_idx { &bt } else { &bm };
            draw_text(rt, label, fmt, r, col);
        }
    }
}

unsafe fn draw_dropdown(
    rt: &ID2D1HwndRenderTarget,
    fonts: &UiFonts,
    rect: Rect,
    label: &str,
    hovered: bool,
    p: &Palette,
) {
    if let Some(bg) = brush(rt, if hovered { p.row_bg_hover } else { p.dropdown_bg }) {
        rt.FillRoundedRectangle(&rect.rr(9.0), &bg);
    }
    if let Some(br) = brush(rt, p.row_border) {
        stroke_rr(rt, rect, 9.0, &br);
    }
    if let (Some(bt), Some(bm)) = (brush(rt, p.text), brush(rt, p.text_muted)) {
        draw_text(
            rt,
            label,
            &fonts.body_center,
            Rect::new(rect.l + 8.0, rect.t, rect.r - 22.0, rect.b),
            &bt,
        );
        draw_text(
            rt,
            "⌄",
            &fonts.body_center,
            Rect::new(rect.r - 22.0, rect.t - 2.0, rect.r - 6.0, rect.b),
            &bm,
        );
    }
}

unsafe fn draw_button(
    rt: &ID2D1HwndRenderTarget,
    fonts: &UiFonts,
    rect: Rect,
    label: &str,
    primary: bool,
    hovered: bool,
    p: &Palette,
) {
    let bg_col = if primary {
        p.accent
    } else if hovered {
        p.row_bg_hover
    } else {
        p.dropdown_bg
    };
    if let Some(bg) = brush(rt, bg_col) {
        rt.FillRoundedRectangle(&rect.rr(9.0), &bg);
    }
    if !primary {
        if let Some(br) = brush(rt, p.row_border) {
            stroke_rr(rt, rect, 9.0, &br);
        }
    }
    let text_col = if primary {
        D2D1_COLOR_F { r: 0.08, g: 0.07, b: 0.06, a: 1.0 }
    } else {
        p.text
    };
    if let Some(tc) = brush(rt, text_col) {
        draw_text(
            rt,
            label,
            if primary { &fonts.body_semi_center } else { &fonts.body_center },
            rect,
            &tc,
        );
    }
}

unsafe fn paint_scrollbar(
    rt: &ID2D1HwndRenderTarget,
    win_w: f32,
    win_h: f32,
    total_h: f32,
    scroll_y: f32,
    p: &Palette,
) {
    let vis_h = (win_h - HEADER_H - 16.0).max(1.0);
    if total_h <= vis_h + 1.0 {
        return;
    }
    let track_t = HEADER_H + 8.0;
    let track_h = (win_h - HEADER_H - 16.0).max(24.0);
    let thumb_h = (track_h * (vis_h / total_h)).max(28.0);
    let max_scroll = (total_h - vis_h).max(1.0);
    let frac = (scroll_y / max_scroll).clamp(0.0, 1.0);
    let ty = track_t + frac * (track_h - thumb_h);
    let r = Rect::new(win_w - 8.0, ty, win_w - 4.0, ty + thumb_h);
    if let Some(sb) = brush(rt, p.pill_active) {
        rt.FillRoundedRectangle(&r.rr(2.0), &sb);
    }
}

unsafe fn paint(st: &mut UiState) {
    if ensure_rt(st).is_err() {
        return;
    }
    let Some(rt) = st.rt.clone() else {
        return;
    };
    let p = st.palette;
    let (mx, my) = st.mouse_pos;
    let w = st.win_w;
    let h = st.win_h;

    rt.BeginDraw();
    rt.Clear(Some(&p.window_bg));

    let Some(b_text) = brush(&rt, p.text) else { let _ = rt.EndDraw(None, None); return; };
    let Some(b_muted) = brush(&rt, p.text_muted) else { let _ = rt.EndDraw(None, None); return; };
    let Some(b_accent) = brush(&rt, p.accent) else { let _ = rt.EndDraw(None, None); return; };
    let Some(b_row) = brush(&rt, p.row_bg) else { let _ = rt.EndDraw(None, None); return; };
    let Some(b_row_hv) = brush(&rt, p.row_bg_hover) else { let _ = rt.EndDraw(None, None); return; };
    let Some(b_row_border) = brush(&rt, p.row_border) else { let _ = rt.EndDraw(None, None); return; };
    let Some(b_win_border) = brush(&rt, p.window_border) else { let _ = rt.EndDraw(None, None); return; };
    let Some(b_header) = brush(&rt, p.sidebar_bg) else { let _ = rt.EndDraw(None, None); return; };
    let Some(b_grid) = brush(&rt, p.grid_line) else { let _ = rt.EndDraw(None, None); return; };

    // Top header background & subtle divider
    let hdr = HeaderLayout::compute(w);
    rt.FillRectangle(&Rect::new(0.0, 0.0, w, HEADER_H).d2d(), &b_header);
    stroke_hline(&rt, 0.0, w, HEADER_H, &b_row_border);

    // Compact pill tab bar (Curves | Games | Settings)
    draw_segmented(
        &rt,
        &st.fonts,
        hdr.tabs_track,
        &TAB_LABELS,
        st.sp_nav_x.value,
        st.nav.index(),
        mx,
        my,
        &p,
    );

    // Live telemetry readout
    let telem = if let Some(s) = &st.live_state {
        format!(
            "CPU {}°C · {} RPM   GPU {}°C · {} RPM",
            s.sensors.cpu_temp_c, s.sensors.cpu_rpm, s.sensors.gpu_temp_c, s.sensors.gpu_rpm
        )
    } else {
        "Service offline".into()
    };
    draw_text(&rt, &telem, &st.fonts.small_right, hdr.telemetry, &b_muted);

    // Minimize button (_)
    if hdr.btn_min.contains(mx, my) {
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: hdr.btn_min.cx(), y: hdr.btn_min.cy() },
                radiusX: 13.0,
                radiusY: 13.0,
            },
            &b_row_hv,
        );
    }
    rt.DrawLine(
        D2D_POINT_2F { x: hdr.btn_min.cx() - 4.5, y: hdr.btn_min.cy() + 2.5 },
        D2D_POINT_2F { x: hdr.btn_min.cx() + 4.5, y: hdr.btn_min.cy() + 2.5 },
        if hdr.btn_min.contains(mx, my) { &b_text } else { &b_muted },
        1.4,
        None,
    );

    // Close button (×)
    if hdr.btn_close.contains(mx, my) {
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: hdr.btn_close.cx(), y: hdr.btn_close.cy() },
                radiusX: 13.0,
                radiusY: 13.0,
            },
            &b_row_hv,
        );
    }
    let ccx = hdr.btn_close.cx();
    let ccy = hdr.btn_close.cy();
    rt.DrawLine(
        D2D_POINT_2F { x: ccx - 4.5, y: ccy - 4.5 },
        D2D_POINT_2F { x: ccx + 4.5, y: ccy + 4.5 },
        if hdr.btn_close.contains(mx, my) { &b_text } else { &b_muted },
        1.4,
        None,
    );
    rt.DrawLine(
        D2D_POINT_2F { x: ccx + 4.5, y: ccy - 4.5 },
        D2D_POINT_2F { x: ccx - 4.5, y: ccy + 4.5 },
        if hdr.btn_close.contains(mx, my) { &b_text } else { &b_muted },
        1.4,
        None,
    );

    // Active view clipped cleanly below header
    let clip = Rect::new(0.0, HEADER_H + 1.0, w, h);
    rt.PushAxisAlignedClip(&clip.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    match st.nav {
        NavTab::Curves => paint_curves(st, &rt, &b_text, &b_muted, &b_accent, &b_row, &b_row_border, &b_grid),
        NavTab::Games => paint_games(st, &rt, &b_text, &b_muted, &b_row, &b_row_border),
        NavTab::Settings => paint_settings(st, &rt, &b_text, &b_muted, &b_row, &b_row_border),
    }
    rt.PopAxisAlignedClip();

    // Floating (i) tooltip for Linked (max temp)
    if st.nav == NavTab::Curves {
        let cl = CurvesLayout::compute(w, h, st.selected_node.is_some());
        if st.linked_info_pinned || cl.hit_info(mx, my) {
            if let Some(bg) = brush(&rt, p.popover_bg) {
                rt.FillRoundedRectangle(&cl.linked_tip.rr(8.0), &bg);
            }
            rt.DrawRoundedRectangle(&cl.linked_tip.rr(8.0), &b_win_border, 1.0, None);
            draw_text(
                &rt,
                "Drives both fans from whichever sensor is hotter (CPU or GPU).",
                &st.fonts.small_center,
                cl.linked_tip,
                &b_text,
            );
        }
    }

    // Floating toast pill on Games/Settings tabs (Curves shows toast inline in bottom bar)
    if st.nav != NavTab::Curves {
        if let Some((msg, _)) = &st.toast {
            let tw = (msg.len() as f32 * 7.2 + 28.0).clamp(110.0, 320.0);
            let tr = Rect::new((w - tw) * 0.5, h - 42.0, (w + tw) * 0.5, h - 14.0);
            if let Some(bg) = brush(&rt, p.popover_bg) {
                rt.FillRoundedRectangle(&tr.rr(10.0), &bg);
            }
            rt.DrawRoundedRectangle(&tr.rr(10.0), &b_win_border, 1.0, None);
            draw_text(&rt, msg, &st.fonts.small_center, tr, &b_accent);
        }
    }

    // Floating frosted popover
    if let Some(pop) = &st.popover {
        paint_popover(&rt, &st.fonts, pop, mx, my, w, h, &p);
    }

    // Outer subtle glass border
    rt.DrawRoundedRectangle(
        &Rect::new(0.5, 0.5, w - 0.5, h - 0.5).rr(8.0),
        &b_win_border,
        1.0,
        None,
    );

    if rt.EndDraw(None, None).is_err() {
        st.rt = None;
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn paint_curves(
    st: &UiState,
    rt: &ID2D1HwndRenderTarget,
    b_text: &ID2D1SolidColorBrush,
    b_muted: &ID2D1SolidColorBrush,
    b_accent: &ID2D1SolidColorBrush,
    b_row: &ID2D1SolidColorBrush,
    b_border: &ID2D1SolidColorBrush,
    b_grid: &ID2D1SolidColorBrush,
) {
    let p = &st.palette;
    let (mx, my) = st.mouse_pos;
    let cl = CurvesLayout::compute(st.win_w, st.win_h, st.selected_node.is_some());

    // Top toolbar
    if st.renaming {
        rt.FillRoundedRectangle(&cl.drop_profile.rr(9.0), b_row);
        rt.DrawRoundedRectangle(&cl.drop_profile.rr(9.0), b_accent, 1.2, None);
        let txt = format!("{}|", st.rename_buf);
        draw_text(
            rt,
            &txt,
            &st.fonts.body,
            Rect::new(cl.drop_profile.l + 10.0, cl.drop_profile.t, cl.drop_profile.r - 8.0, cl.drop_profile.b),
            b_text,
        );
    } else {
        let label = profile_display_name(&st.selected_profile);
        draw_dropdown(rt, &st.fonts, cl.drop_profile, &label, cl.drop_profile.contains(mx, my), p);
    }
    draw_button(rt, &st.fonts, cl.btn_add, "+", false, cl.btn_add.contains(mx, my), p);
    draw_button(rt, &st.fonts, cl.btn_rename, "Rename", false, cl.btn_rename.contains(mx, my), p);
    draw_button(rt, &st.fonts, cl.btn_del, "Delete", false, cl.btn_del.contains(mx, my), p);

    if !st.draft_linked {
        draw_segmented(
            rt,
            &st.fonts,
            cl.sensor_track,
            &["CPU", "GPU"],
            st.sp_curve_tab.value,
            if st.active_tab == ActiveTab::Cpu { 0 } else { 1 },
            mx,
            my,
            p,
        );
    }
    draw_checkbox(rt, cl.linked_check, st.draft_linked, p);
    draw_text(rt, "Linked (max temp)", &st.fonts.small, cl.linked_label, b_muted);

    let info_hv = st.linked_info_pinned || cl.hit_info(mx, my);
    rt.DrawEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cl.info_center.0, y: cl.info_center.1 },
            radiusX: 7.5,
            radiusY: 7.5,
        },
        if info_hv { b_text } else { b_border },
        1.2,
        None,
    );
    draw_text(
        rt,
        "i",
        &st.fonts.small_center,
        Rect::new(cl.info_center.0 - 7.5, cl.info_center.1 - 7.5, cl.info_center.0 + 7.5, cl.info_center.1 + 7.5),
        if info_hv { b_text } else { b_muted },
    );

    // Main curve graph card
    rt.FillRoundedRectangle(&cl.graph_card.rr(12.0), b_row);
    stroke_rr(rt, cl.graph_card, 12.0, b_border);
    if let Some(pb) = brush(rt, p.plot_bg) {
        rt.FillRoundedRectangle(&cl.plot.rr(6.0), &pb);
    }
    if let Some(pbr) = brush(rt, p.plot_border) {
        stroke_rr(rt, cl.plot, 6.0, &pbr);
    }

    // Horizontal gridlines & Y axis labels
    for pct in (0..=100).step_by(25) {
        let y = cl.plot.b - (pct as f32 / 100.0) * cl.plot.h();
        if pct > 0 && pct < 100 {
            stroke_hline(rt, cl.plot.l, cl.plot.r, y, b_grid);
        }
        draw_text(
            rt,
            &format!("{pct}%"),
            &st.fonts.small_right,
            Rect::new(cl.graph_card.l + 6.0, y - 8.0, cl.plot.l - 8.0, y + 8.0),
            b_muted,
        );
    }
    // Vertical gridlines & X axis labels
    for temp in (30..=90).step_by(10) {
        let x = temp_to_x(temp as f32, cl.plot);
        if temp > 30 {
            stroke_vline(rt, x, cl.plot.t, cl.plot.b, b_grid);
        }
        draw_text(
            rt,
            &format!("{temp}°"),
            &st.fonts.small_center,
            Rect::new(x - 14.0, cl.plot.b + 4.0, x + 14.0, cl.plot.b + 22.0),
            b_muted,
        );
    }

    // Subtle hairline hover crosshair inside plot area
    if st.popover.is_none() && cl.plot.contains(mx, my) {
        let ch_col = if p.is_dark {
            D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.18 }
        } else {
            D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.18 }
        };
        if let Some(ch) = brush(rt, ch_col) {
            rt.DrawLine(D2D_POINT_2F { x: mx, y: cl.plot.t }, D2D_POINT_2F { x: mx, y: cl.plot.b }, &ch, 1.0, None);
            rt.DrawLine(D2D_POINT_2F { x: cl.plot.l, y: my }, D2D_POINT_2F { x: cl.plot.r, y: my }, &ch, 1.0, None);
        }
    }

    let curve = active_curve(st);
    let mut pts: Vec<D2D_POINT_2F> = curve
        .points
        .iter()
        .map(|pt| {
            let (px, py) = temp_speed_to_screen(pt.temp_c as f32, pt.speed_pct as f32, cl.plot);
            D2D_POINT_2F { x: px, y: py }
        })
        .collect();
    if let (Some(first), Some(last)) = (pts.first().copied(), pts.last().copied()) {
        if first.x > cl.plot.l { pts.insert(0, D2D_POINT_2F { x: cl.plot.l, y: first.y }); }
        if last.x < cl.plot.r { pts.push(D2D_POINT_2F { x: cl.plot.r, y: last.y }); }
    }
    if pts.len() >= 2 {
        if let Ok(geom) = st.d2d.CreatePathGeometry() {
            if let Ok(sink) = geom.Open() {
                sink.BeginFigure(D2D_POINT_2F { x: pts[0].x, y: cl.plot.b }, D2D1_FIGURE_BEGIN_FILLED);
                for pt in &pts { sink.AddLine(*pt); }
                sink.AddLine(D2D_POINT_2F { x: pts[pts.len() - 1].x, y: cl.plot.b });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sink.Close();
                let stops = [
                    D2D1_GRADIENT_STOP { position: 0.0, color: p.accent_soft },
                    D2D1_GRADIENT_STOP { position: 1.0, color: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 } },
                ];
                if let Ok(sc) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) {
                    let gp = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: D2D_POINT_2F { x: cl.plot.l, y: cl.plot.t },
                        endPoint: D2D_POINT_2F { x: cl.plot.l, y: cl.plot.b },
                    };
                    if let Ok(gb) = rt.CreateLinearGradientBrush(&gp, None, &sc) {
                        rt.FillGeometry(&geom, &gb, None);
                    }
                }
            }
        }
        for pair in pts.windows(2) {
            rt.DrawLine(pair[0], pair[1], b_accent, 2.2, None);
        }
    }

    // Control points
    for (i, cp) in curve.points.iter().enumerate() {
        let (px, py) = temp_speed_to_screen(cp.temp_c as f32, cp.speed_pct as f32, cl.plot);
        let selected = st.selected_node == Some(i);
        let hl = st.drag_idx == Some(i) || st.hover_idx == Some(i);
        let r = if selected || hl { 5.8 } else { 4.8 };
        if hl || selected {
            if let Some(gb) = brush(rt, p.accent_soft) {
                rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: px, y: py }, radiusX: 12.0, radiusY: 12.0 }, &gb);
            }
        }
        rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: px, y: py }, radiusX: r, radiusY: r }, b_accent);
        if selected {
            rt.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: px, y: py },
                    radiusX: 8.5,
                    radiusY: 8.5,
                },
                b_text,
                1.8,
                None,
            );
        }
        if hl {
            let lbl = format!("{}°C · {}%", cp.temp_c, cp.speed_pct);
            let tx = (px - 38.0).clamp(cl.plot.l, cl.plot.r - 76.0);
            let ty = (py - 30.0).max(cl.plot.t);
            let tip = Rect::new(tx, ty, tx + 76.0, ty + 20.0);
            if let Some(pb) = brush(rt, p.popover_bg) {
                rt.FillRoundedRectangle(&tip.rr(7.0), &pb);
            }
            rt.DrawRoundedRectangle(&tip.rr(7.0), b_border, 1.0, None);
            draw_text(rt, &lbl, &st.fonts.small_center, tip, b_text);
        }
    }

    // Hollow high-contrast live sensor beacon + vertical hairline guide
    if let Some(s) = &st.live_state {
        let temp = if st.draft_linked {
            s.sensors.cpu_temp_c.max(s.sensors.gpu_temp_c) as f32
        } else {
            match st.active_tab {
                ActiveTab::Cpu => s.sensors.cpu_temp_c as f32,
                ActiveTab::Gpu => s.sensors.gpu_temp_c as f32,
            }
        };
        let speed = eval_curve(curve, temp);
        let (dx, dy) = temp_speed_to_screen(temp.clamp(MIN_TEMP, MAX_TEMP), speed, cl.plot);
        let guide_col = D2D1_COLOR_F {
            r: p.text_muted.r,
            g: p.text_muted.g,
            b: p.text_muted.b,
            a: 0.35,
        };
        if let Some(gl) = brush(rt, guide_col) {
            rt.DrawLine(
                D2D_POINT_2F { x: dx, y: dy },
                D2D_POINT_2F { x: dx, y: cl.plot.b },
                &gl,
                1.0,
                None,
            );
        }
        if let Some(gb) = brush(rt, p.accent_soft) {
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: dx, y: dy }, radiusX: 10.0, radiusY: 10.0 }, &gb);
        }
        let center_col = D2D1_COLOR_F {
            r: p.window_bg.r,
            g: p.window_bg.g,
            b: p.window_bg.b,
            a: 0.96,
        };
        if let Some(cb) = brush(rt, center_col) {
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: dx, y: dy }, radiusX: 5.5, radiusY: 5.5 }, &cb);
        }
        rt.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: dx, y: dy }, radiusX: 5.5, radiusY: 5.5 }, b_text, 2.2, None);
    }

    // Bottom action bar: node stepper + hint/toast on left, Revert / Test / Save on right
    if let Some(sel_idx) = st.selected_node {
        if let Some(cp) = curve.points.get(sel_idx) {
            draw_button(rt, &st.fonts, cl.node_temp_dec, "-", false, cl.node_temp_dec.contains(mx, my), p);
            let t_editing = st.node_edit == Some(NodeEditField::Temp);
            let t_txt = if t_editing {
                format!("{}|", st.node_edit_buf)
            } else {
                format!("{}°C", cp.temp_c)
            };
            if let Some(bg) = brush(rt, if t_editing { p.pill_active } else { p.dropdown_bg }) {
                rt.FillRoundedRectangle(&cl.node_temp_val.rr(6.0), &bg);
            }
            rt.DrawRoundedRectangle(&cl.node_temp_val.rr(6.0), if t_editing { b_accent } else { b_border }, 1.0, None);
            draw_text(rt, &t_txt, &st.fonts.small_center, cl.node_temp_val, b_text);
            draw_button(rt, &st.fonts, cl.node_temp_inc, "+", false, cl.node_temp_inc.contains(mx, my), p);

            draw_text(rt, "·", &st.fonts.small_center, cl.node_sep, b_muted);

            draw_button(rt, &st.fonts, cl.node_spd_dec, "-", false, cl.node_spd_dec.contains(mx, my), p);
            let s_editing = st.node_edit == Some(NodeEditField::Speed);
            let s_txt = if s_editing {
                format!("{}|", st.node_edit_buf)
            } else {
                format!("{}%", cp.speed_pct)
            };
            if let Some(bg) = brush(rt, if s_editing { p.pill_active } else { p.dropdown_bg }) {
                rt.FillRoundedRectangle(&cl.node_spd_val.rr(6.0), &bg);
            }
            rt.DrawRoundedRectangle(&cl.node_spd_val.rr(6.0), if s_editing { b_accent } else { b_border }, 1.0, None);
            draw_text(rt, &s_txt, &st.fonts.small_center, cl.node_spd_val, b_text);
            draw_button(rt, &st.fonts, cl.node_spd_inc, "+", false, cl.node_spd_inc.contains(mx, my), p);
        }
    }

    if let Some((msg, _)) = &st.toast {
        draw_text(rt, msg, &st.fonts.small, cl.hint_rect, b_accent);
    } else if st.selected_node.is_none() {
        draw_text(
            rt,
            "Double-click to add · Right-click to delete",
            &st.fonts.small,
            cl.hint_rect,
            b_muted,
        );
    }

    if st.curve_dirty {
        draw_button(rt, &st.fonts, cl.btn_revert, "Revert", false, cl.btn_revert.contains(mx, my), p);
    }
    let ts = effective_test_secs(st);
    let test_lbl = if ts > 0 { format!("Stop Test ({ts}s)") } else { "Test 15s".into() };
    draw_button(rt, &st.fonts, cl.btn_test, &test_lbl, false, cl.btn_test.contains(mx, my), p);
    draw_button(rt, &st.fonts, cl.btn_save, "Save", true, cl.btn_save.contains(mx, my), p);
}

unsafe fn paint_games(
    st: &UiState,
    rt: &ID2D1HwndRenderTarget,
    b_text: &ID2D1SolidColorBrush,
    b_muted: &ID2D1SolidColorBrush,
    b_row: &ID2D1SolidColorBrush,
    b_border: &ID2D1SolidColorBrush,
) {
    let p = &st.palette;
    let (mx, my) = st.mouse_pos;
    let games = list_custom_games(&st.config);
    let dirs = &st.config.game_detection.watch_dirs;
    let gl = GamesLayout::compute(st.win_w, snap_px(st.games_scroll_y, st.dpi_scale), games.len(), dirs.len());
    let l_in = gl.group.l + 16.0;
    let r_in = gl.group.r - 16.0;

    rt.FillRoundedRectangle(&gl.group.rr(12.0), b_row);
    stroke_rr(rt, gl.group, 12.0, b_border);
    let y1 = gl.group.t + 48.0;
    let y2 = gl.group.t + 96.0;
    stroke_hline(rt, l_in, r_in, y1, b_border);
    stroke_hline(rt, l_in, r_in, y2, b_border);

    draw_text(rt, "Game Mode", &st.fonts.body, Rect::new(l_in, gl.group.t, r_in - 60.0, y1), b_text);
    draw_toggle(rt, gl.toggle_game_mode, st.sp_tog_game_mode.value, p);

    draw_text(rt, "Default game profile", &st.fonts.body, Rect::new(l_in, y1, gl.drop_default_prof.l - 12.0, y2), b_text);
    draw_dropdown(
        rt,
        &st.fonts,
        gl.drop_default_prof,
        &profile_display_name(&st.config.game_detection.default_profile),
        gl.drop_default_prof.contains(mx, my),
        p,
    );

    draw_text(rt, "Post-game cooldown", &st.fonts.body, Rect::new(l_in, y2, gl.cooldown_track.l - 12.0, gl.group.b), b_text);
    draw_segmented(
        rt,
        &st.fonts,
        gl.cooldown_track,
        &["0s", "30s", "45s", "60s"],
        st.sp_cooldown.value,
        cooldown_index(st.config.game_detection.cooldown_secs),
        mx,
        my,
        p,
    );

    draw_text(rt, "Custom games", &st.fonts.small_semi, gl.header_custom, b_muted);
    draw_button(rt, &st.fonts, gl.btn_add_running, "+ Running app", false, gl.btn_add_running.contains(mx, my), p);
    draw_button(rt, &st.fonts, gl.btn_browse_exe, "Browse .exe", false, gl.btn_browse_exe.contains(mx, my), p);

    rt.FillRoundedRectangle(&gl.games_card.rr(12.0), b_row);
    stroke_rr(rt, gl.games_card, 12.0, b_border);
    if games.is_empty() {
        draw_text(
            rt,
            "No custom games yet. Add a running app or browse an .exe",
            &st.fonts.small_center,
            gl.games_card,
            b_muted,
        );
    } else {
        for (i, exe) in games.iter().enumerate() {
            let (label_r, drop_r, del_r) = gl.game_row_rects(i);
            draw_text(rt, exe, &st.fonts.body, label_r, b_text);
            let prof = st
                .config
                .game_detection
                .overrides
                .get(exe)
                .map(|s| profile_display_name(s))
                .unwrap_or_else(|| "Default".into());
            draw_dropdown(rt, &st.fonts, drop_r, &prof, drop_r.contains(mx, my), p);
            draw_button(rt, &st.fonts, del_r, "×", false, del_r.contains(mx, my), p);
        }
    }

    draw_text(rt, "Watched folders", &st.fonts.small_semi, gl.header_watch, b_muted);
    rt.FillRoundedRectangle(&gl.watch_card.rr(12.0), b_row);
    stroke_rr(rt, gl.watch_card, 12.0, b_border);
    if dirs.is_empty() {
        draw_text(rt, "No watched folders configured", &st.fonts.small_center, gl.watch_card, b_muted);
    } else {
        for (i, dir) in dirs.iter().enumerate() {
            let (label_r, del_r) = gl.watch_row_rects(i);
            draw_text(rt, dir, &st.fonts.small, label_r, b_muted);
            draw_button(rt, &st.fonts, del_r, "×", false, del_r.contains(mx, my), p);
        }
    }

    paint_scrollbar(rt, st.win_w, st.win_h, gl.total_h, st.games_scroll_y, p);
}

unsafe fn paint_settings(
    st: &UiState,
    rt: &ID2D1HwndRenderTarget,
    b_text: &ID2D1SolidColorBrush,
    b_muted: &ID2D1SolidColorBrush,
    b_row: &ID2D1SolidColorBrush,
    b_border: &ID2D1SolidColorBrush,
) {
    let p = &st.palette;
    let (mx, my) = st.mouse_pos;
    let sl = SettingsLayout::compute(st.win_w, snap_px(st.settings_scroll_y, st.dpi_scale));
    let l_in = sl.card_appear.l + 16.0;
    let r_in = sl.card_appear.r - 16.0;
    let row_h = 48.0;

    // 1. Appearance
    draw_text(rt, "Appearance", &st.fonts.small_semi, sl.h_appear, b_muted);
    rt.FillRoundedRectangle(&sl.card_appear.rr(12.0), b_row);
    stroke_rr(rt, sl.card_appear, 12.0, b_border);
    for i in 1..6 {
        let y = sl.card_appear.t + row_h * i as f32;
        stroke_hline(rt, l_in, r_in, y, b_border);
    }

    draw_text(rt, "Theme", &st.fonts.body, Rect::new(l_in, sl.card_appear.t, sl.theme_track.l - 12.0, sl.card_appear.t + row_h), b_text);
    draw_segmented(rt, &st.fonts, sl.theme_track, &["Dark", "Light", "System"], st.sp_theme.value, theme_index(st.config.ui.theme), mx, my, p);

    let r1 = sl.card_appear.t + row_h;
    draw_text(rt, "Background", &st.fonts.body, Rect::new(l_in, r1, sl.glass_track.l - 12.0, r1 + row_h), b_text);
    draw_segmented(rt, &st.fonts, sl.glass_track, &["Live", "Wallpaper", "Solid"], st.sp_glass.value, backdrop_index(st.config.ui.effective_backdrop()), mx, my, p);

    let r2 = r1 + row_h;
    draw_text(rt, "Accent", &st.fonts.body, Rect::new(l_in, r2, l_in + 160.0, r2 + row_h), b_text);
    let current_accent = st.config.ui.accent.trim();
    for i in 0..=ACCENT_PRESETS.len() {
        let (cx, cy) = sl.accent_dot_center(i);
        let (col, active) = if i == 0 {
            (st.wallpaper_accent, current_accent.is_empty())
        } else {
            let (hex, rgb_u32) = ACCENT_PRESETS[i - 1];
            let rgb = Rgb::new(
                ((rgb_u32 >> 16) & 0xFF) as f32 / 255.0,
                ((rgb_u32 >> 8) & 0xFF) as f32 / 255.0,
                (rgb_u32 & 0xFF) as f32 / 255.0,
            );
            (rgb.to_d2d(1.0), current_accent.eq_ignore_ascii_case(hex))
        };
        if active {
            rt.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 11.5, radiusY: 11.5 }, b_text, 2.0, None);
        }
        if let Some(db) = brush(rt, col) {
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 9.0, radiusY: 9.0 }, &db);
        }
        if i == 0 {
            if let Some(tb) = brush(rt, D2D1_COLOR_F { r: 0.08, g: 0.07, b: 0.06, a: 0.95 }) {
                draw_text(rt, "A", &st.fonts.small_center, Rect::new(cx - 9.0, cy - 9.0, cx + 9.0, cy + 9.0), &tb);
            }
        }
    }

    let r3 = r2 + row_h;
    draw_text(rt, "Scale", &st.fonts.body, Rect::new(l_in, r3, sl.scale_track.l - 12.0, r3 + row_h), b_text);
    draw_segmented(rt, &st.fonts, sl.scale_track, &["100%", "110%", "125%", "140%"], st.sp_scale.value, scale_index(st.config.ui.scale_pct), mx, my, p);

    let r4 = r3 + row_h;
    draw_text(rt, "Font", &st.fonts.body, Rect::new(l_in, r4, sl.drop_font.l - 12.0, r4 + row_h), b_text);
    draw_dropdown(rt, &st.fonts, sl.drop_font, &st.config.ui.font, sl.drop_font.contains(mx, my), p);

    let r5 = r4 + row_h;
    draw_text(rt, "Animations", &st.fonts.body, Rect::new(l_in, r5, sl.anims_track.l - 12.0, r5 + row_h), b_text);
    draw_segmented(rt, &st.fonts, sl.anims_track, &["On", "Off"], st.sp_anims.value, if st.config.ui.animations { 0 } else { 1 }, mx, my, p);

    // 2. Behavior
    draw_text(rt, "Behavior", &st.fonts.small_semi, sl.h_behavior, b_muted);
    rt.FillRoundedRectangle(&sl.card_behavior.rr(12.0), b_row);
    stroke_rr(rt, sl.card_behavior, 12.0, b_border);
    for i in 1..4 {
        let y = sl.card_behavior.t + row_h * i as f32;
        stroke_hline(rt, l_in, r_in, y, b_border);
    }

    let b0 = sl.card_behavior.t;
    draw_text(rt, "AC default profile", &st.fonts.body, Rect::new(l_in, b0, sl.drop_ac.l - 12.0, b0 + row_h), b_text);
    draw_dropdown(rt, &st.fonts, sl.drop_ac, &profile_display_name(&st.config.ac_profile), sl.drop_ac.contains(mx, my), p);

    let b1 = b0 + row_h;
    draw_text(rt, "Battery default profile", &st.fonts.body, Rect::new(l_in, b1, sl.drop_bat.l - 12.0, b1 + row_h), b_text);
    draw_dropdown(rt, &st.fonts, sl.drop_bat, &profile_display_name(&st.config.battery_profile), sl.drop_bat.contains(mx, my), p);

    let b2 = b1 + row_h;
    draw_text(rt, "Auto-clear manual on game exit", &st.fonts.body, Rect::new(l_in, b2, sl.toggle_auto_clear.l - 12.0, b2 + row_h), b_text);
    draw_toggle(rt, sl.toggle_auto_clear, st.sp_tog_auto_clear.value, p);

    let b3 = b2 + row_h;
    draw_text(rt, "Curve smoothness", &st.fonts.body, Rect::new(l_in, b3, sl.smooth_track.l - 12.0, b3 + row_h), b_text);
    draw_segmented(
        rt,
        &st.fonts,
        sl.smooth_track,
        &["Smooth", "Balanced", "Instant"],
        st.sp_smooth.value,
        smooth_index(st.config.hysteresis_c, st.config.max_ramp_step_pct),
        mx,
        my,
        p,
    );

    // 3. Startup & Shortcuts
    draw_text(rt, "Startup & Shortcuts", &st.fonts.small_semi, sl.h_startup, b_muted);
    rt.FillRoundedRectangle(&sl.card_startup.rr(12.0), b_row);
    stroke_rr(rt, sl.card_startup, 12.0, b_border);
    let sy1 = sl.card_startup.t + row_h;
    stroke_hline(rt, l_in, r_in, sy1, b_border);

    draw_text(rt, "Start with Windows", &st.fonts.body, Rect::new(l_in, sl.card_startup.t, sl.toggle_autostart.l - 12.0, sy1), b_text);
    draw_toggle(rt, sl.toggle_autostart, st.sp_tog_autostart.value, p);

    draw_text(rt, "Desktop shortcut", &st.fonts.body, Rect::new(l_in, sy1, sl.toggle_desktop.l - 12.0, sl.card_startup.b), b_text);
    draw_toggle(rt, sl.toggle_desktop, st.sp_tog_desktop.value, p);

    // 4. Service & Config
    draw_text(rt, "Service & Config", &st.fonts.small_semi, sl.h_service, b_muted);
    rt.FillRoundedRectangle(&sl.card_service.rr(12.0), b_row);
    stroke_rr(rt, sl.card_service, 12.0, b_border);
    let vy1 = sl.card_service.t + row_h;
    let vy2 = sl.card_service.t + row_h * 2.0;
    stroke_hline(rt, l_in, r_in, vy1, b_border);
    stroke_hline(rt, l_in, r_in, vy2, b_border);

    let svc_status = if st.service_online { "Windows Service · Running" } else { "Windows Service · Offline" };
    draw_text(rt, svc_status, &st.fonts.body, Rect::new(l_in, sl.card_service.t, sl.btn_service.l - 12.0, vy1), b_text);
    let (svc_lbl, svc_primary) = if st.service_online { ("Uninstall", false) } else { ("Install & Start", true) };
    draw_button(rt, &st.fonts, sl.btn_service, svc_lbl, svc_primary, sl.btn_service.contains(mx, my), p);

    draw_text(rt, "Configuration file", &st.fonts.body, Rect::new(l_in, vy1, sl.btn_open_cfg.l - 12.0, vy2), b_text);
    draw_button(rt, &st.fonts, sl.btn_open_cfg, "Open config.toml", false, sl.btn_open_cfg.contains(mx, my), p);

    let upd_state = st
        .update_state
        .lock()
        .map(|g| g.clone())
        .unwrap_or(UpdateUiState::Idle);
    let ver = crate::updater::CURRENT_VERSION;
    let (upd_text, upd_btn, upd_primary) = match &upd_state {
        UpdateUiState::Idle => (format!("Version v{ver}"), "Check updates".to_string(), false),
        UpdateUiState::Checking => (format!("Version v{ver} · Checking..."), "Checking...".to_string(), false),
        UpdateUiState::UpToDate => (format!("Version v{ver} · Up to date"), "Check updates".to_string(), false),
        UpdateUiState::Available(rel) => (format!("Update available: {}", rel.tag), "Update".to_string(), true),
        UpdateUiState::Updating(tag) => (format!("Updating to {tag}..."), "Updating...".to_string(), false),
        UpdateUiState::Failed(e) => (format!("Update error: {e}"), "Check updates".to_string(), false),
    };
    draw_text(rt, &upd_text, &st.fonts.body, Rect::new(l_in, vy2, sl.btn_update.l - 12.0, sl.card_service.b), b_text);
    draw_button(rt, &st.fonts, sl.btn_update, &upd_btn, upd_primary, sl.btn_update.contains(mx, my), p);

    paint_scrollbar(rt, st.win_w, st.win_h, sl.total_h, st.settings_scroll_y, p);
}

#[allow(clippy::too_many_arguments)]
unsafe fn paint_popover(
    rt: &ID2D1HwndRenderTarget,
    fonts: &UiFonts,
    pop: &PopoverState,
    mx: f32,
    my: f32,
    win_w: f32,
    win_h: f32,
    p: &Palette,
) {
    let pr = pop.rect(win_w, win_h);
    if let Some(bg) = brush(rt, p.popover_bg) {
        rt.FillRoundedRectangle(&pr.rr(10.0), &bg);
    }
    if let Some(br) = brush(rt, p.window_border) {
        stroke_rr(rt, pr, 10.0, &br);
    }
    let visible = pop.visible_rows();
    for i in 0..visible {
        if let Some(item) = pop.items.get(pop.scroll + i) {
            let r = pop.item_rect(i, win_w, win_h);
            let sel = pop.selected.as_deref().map(|s| s.eq_ignore_ascii_case(item)).unwrap_or(false);
            let hv = r.contains(mx, my);
            if sel || hv {
                if let Some(hb) = brush(rt, if sel { p.accent_soft } else { p.pill_hover }) {
                    rt.FillRoundedRectangle(&r.rr(6.0), &hb);
                }
            }
            let display = match pop.kind {
                PopoverKind::Font | PopoverKind::RunningApps => item.clone(),
                _ => profile_display_name(item),
            };
            if let Some(tc) = brush(rt, if sel { p.accent } else { p.text }) {
                draw_text(rt, &display, &fonts.body, Rect::new(r.l + 10.0, r.t, r.r - 8.0, r.b), &tc);
            }
        }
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

fn list_all_profiles(cfg: &Config) -> Vec<String> {
    let mut out = vec!["auto".to_string()];
    out.extend(list_curve_profiles(cfg));
    out.push("max".to_string());
    out
}

fn list_custom_games(cfg: &Config) -> Vec<String> {
    let mut set = BTreeSet::new();
    for e in &cfg.game_detection.allowlist {
        set.insert(e.to_ascii_lowercase());
    }
    for k in cfg.game_detection.overrides.keys() {
        set.insert(k.to_ascii_lowercase());
    }
    set.into_iter().collect()
}

fn profile_display_name(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Unknown".into(),
    }
}

fn cooldown_index(secs: u32) -> usize {
    COOLDOWN_CHOICES.iter().position(|&c| c == secs).unwrap_or(2)
}

fn theme_index(m: ThemeMode) -> usize {
    match m {
        ThemeMode::Dark => 0,
        ThemeMode::Light => 1,
        ThemeMode::System => 2,
    }
}

fn backdrop_index(b: BackdropMode) -> usize {
    match b {
        BackdropMode::Live => 0,
        BackdropMode::Wallpaper => 1,
        BackdropMode::Solid => 2,
    }
}

fn scale_index(pct: u16) -> usize {
    SCALE_CHOICES
        .iter()
        .position(|&p| p == pct)
        .unwrap_or(0)
}

fn smooth_index(hyst: u8, step: u8) -> usize {
    if hyst == 0 && step == 0 {
        2
    } else if hyst >= 3 || step <= 4 {
        0
    } else {
        1
    }
}

fn list_running_exes() -> Vec<String> {
    const IGNORE: &[&str] = &[
        "system", "registry", "smss.exe", "csrss.exe", "wininit.exe", "services.exe",
        "lsass.exe", "svchost.exe", "fontdrvhost.exe", "winlogon.exe", "dwm.exe",
        "explorer.exe", "sihost.exe", "taskhostw.exe", "ctfmon.exe", "conhost.exe",
        "aeris-fan.exe", "searchhost.exe", "startmenuexperiencehost.exe", "shellexperiencehost.exe",
        "runtimebroker.exe", "dllhost.exe", "spoolsv.exe", "audiodg.exe",
    ];
    let mut set = BTreeSet::new();
    unsafe {
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut pe = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snap, &mut pe).is_ok() {
                loop {
                    let end = pe.szExeFile.iter().position(|&c| c == 0).unwrap_or(pe.szExeFile.len());
                    let name = String::from_utf16_lossy(&pe.szExeFile[..end]).to_ascii_lowercase();
                    if name.ends_with(".exe") && !IGNORE.contains(&name.as_str()) {
                        set.insert(name);
                    }
                    if Process32NextW(snap, &mut pe).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
    }
    set.into_iter().collect()
}

fn browse_exe(owner: HWND) -> Option<String> {
    let mut buf = [0u16; 260];
    let filter: Vec<u16> = "Executables (*.exe)\0*.exe\0All Files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    let ok = unsafe { GetOpenFileNameW(&mut ofn).as_bool() };
    if !ok {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = String::from_utf16_lossy(&buf[..end]);
    std::path::Path::new(&path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
}

fn temp_to_x(temp: f32, plot: Rect) -> f32 {
    let t = ((temp - MIN_TEMP) / (MAX_TEMP - MIN_TEMP)).clamp(0.0, 1.0);
    plot.l + t * plot.w()
}

fn temp_speed_to_screen(temp: f32, speed: f32, plot: Rect) -> (f32, f32) {
    (temp_to_x(temp, plot), plot.b - (speed.clamp(0.0, 100.0) / 100.0) * plot.h())
}

fn screen_to_temp_speed(x: f32, y: f32, plot: Rect) -> (u8, u8) {
    let tx = ((x - plot.l) / plot.w()).clamp(0.0, 1.0);
    let ty = ((plot.b - y) / plot.h()).clamp(0.0, 1.0);
    ((MIN_TEMP + tx * (MAX_TEMP - MIN_TEMP)).round() as u8, (ty * 100.0).round() as u8)
}

fn hit_test_point(curve: &FanCurve, x: f32, y: f32, plot: Rect, radius: f32) -> Option<usize> {
    let r2 = radius * radius;
    curve.points.iter().enumerate().find_map(|(i, pt)| {
        let (px, py) = temp_speed_to_screen(pt.temp_c as f32, pt.speed_pct as f32, plot);
        let dx = x - px;
        let dy = y - py;
        (dx * dx + dy * dy <= r2).then_some(i)
    })
}

fn eval_curve(curve: &FanCurve, temp_c: f32) -> f32 {
    let pts = &curve.points;
    if pts.is_empty() { return 50.0; }
    if temp_c <= pts[0].temp_c as f32 { return pts[0].speed_pct as f32; }
    for w in pts.windows(2) {
        let (t0, s0) = (w[0].temp_c as f32, w[0].speed_pct as f32);
        let (t1, s1) = (w[1].temp_c as f32, w[1].speed_pct as f32);
        if temp_c <= t1 {
            let frac = ((temp_c - t0) / (t1 - t0).max(0.001)).clamp(0.0, 1.0);
            return s0 + frac * (s1 - s0);
        }
    }
    pts[pts.len() - 1].speed_pct as f32
}

fn clamp_point_drag(curve: &mut FanCurve, idx: usize, temp_c: u8, speed_pct: u8) {
    if idx >= curve.points.len() { return; }
    let min_t = if idx == 0 { MIN_TEMP as u8 } else { curve.points[idx - 1].temp_c.saturating_add(1) };
    let max_t = if idx + 1 >= curve.points.len() { MAX_TEMP as u8 } else { curve.points[idx + 1].temp_c.saturating_sub(1) };
    curve.points[idx].temp_c = temp_c.clamp(min_t, max_t.max(min_t));
    curve.points[idx].speed_pct = speed_pct.clamp(0, 100);
}

fn add_curve_point(curve: &mut FanCurve, temp_c: u8, speed_pct: u8) -> Option<usize> {
    if curve.points.iter().any(|pt| pt.temp_c.abs_diff(temp_c) < 2) {
        return None;
    }
    let clamped_t = temp_c.clamp(MIN_TEMP as u8, MAX_TEMP as u8);
    curve.points.push(CurvePoint {
        temp_c: clamped_t,
        speed_pct: speed_pct.clamp(0, 100),
    });
    curve.points.sort_by_key(|pt| pt.temp_c);
    curve.points.iter().position(|pt| pt.temp_c == clamped_t)
}

fn remove_curve_point(curve: &mut FanCurve, idx: usize) -> bool {
    if curve.points.len() <= 2 || idx >= curve.points.len() { return false; }
    curve.points.remove(idx);
    true
}

fn default_quiet_curve() -> FanCurve {
    FanCurve {
        points: vec![
            CurvePoint { temp_c: 40, speed_pct: 20 },
            CurvePoint { temp_c: 55, speed_pct: 32 },
            CurvePoint { temp_c: 70, speed_pct: 52 },
            CurvePoint { temp_c: 85, speed_pct: 80 },
        ],
    }
}

fn default_gaming_curve() -> FanCurve {
    FanCurve {
        points: vec![
            CurvePoint { temp_c: 40, speed_pct: 35 },
            CurvePoint { temp_c: 55, speed_pct: 55 },
            CurvePoint { temp_c: 70, speed_pct: 78 },
            CurvePoint { temp_c: 82, speed_pct: 95 },
        ],
    }
}

fn extract_curves(config: &Config, profile_name: &str) -> (FanCurve, FanCurve, bool) {
    let fallback = if profile_name.eq_ignore_ascii_case("quiet") {
        default_quiet_curve()
    } else {
        default_gaming_curve()
    };
    if let Some(prof) = config.profiles.get(profile_name) {
        (
            prof.cpu_curve.clone().unwrap_or_else(|| fallback.clone()),
            prof.gpu_curve.clone().unwrap_or_else(|| fallback.clone()),
            prof.linked,
        )
    } else {
        (fallback.clone(), fallback, false)
    }
}

fn default_config() -> Config {
    let mut profiles = BTreeMap::new();
    profiles.insert("auto".into(), Profile { mode: FanMode::Auto, linked: false, manual_cpu_pct: None, manual_gpu_pct: None, cpu_curve: Some(default_quiet_curve()), gpu_curve: Some(default_quiet_curve()) });
    profiles.insert("quiet".into(), Profile { mode: FanMode::Custom, linked: true, manual_cpu_pct: None, manual_gpu_pct: None, cpu_curve: Some(default_quiet_curve()), gpu_curve: Some(default_quiet_curve()) });
    profiles.insert("gaming".into(), Profile { mode: FanMode::Custom, linked: false, manual_cpu_pct: None, manual_gpu_pct: None, cpu_curve: Some(default_gaming_curve()), gpu_curve: Some(default_gaming_curve()) });
    profiles.insert("max".into(), Profile { mode: FanMode::Max, linked: false, manual_cpu_pct: None, manual_gpu_pct: None, cpu_curve: None, gpu_curve: None });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eval_curve_interpolates_and_clamps() {
        let c = FanCurve {
            points: vec![
                CurvePoint { temp_c: 40, speed_pct: 20 },
                CurvePoint { temp_c: 60, speed_pct: 60 },
            ],
        };
        assert_eq!(eval_curve(&c, 30.0), 20.0);
        assert_eq!(eval_curve(&c, 50.0), 40.0);
        assert_eq!(eval_curve(&c, 90.0), 60.0);
    }

    #[test]
    fn clamp_point_drag_respects_neighbors() {
        let mut c = default_quiet_curve();
        clamp_point_drag(&mut c, 1, 90, 120);
        assert_eq!(c.points[1].temp_c, 69);
        assert_eq!(c.points[1].speed_pct, 100);
        clamp_point_drag(&mut c, 1, 35, 0);
        assert_eq!(c.points[1].temp_c, 41);
        assert_eq!(c.points[1].speed_pct, 0);
    }

    #[test]
    fn add_and_remove_points() {
        let mut c = FanCurve {
            points: vec![
                CurvePoint { temp_c: 40, speed_pct: 20 },
                CurvePoint { temp_c: 80, speed_pct: 80 },
            ],
        };
        assert!(!remove_curve_point(&mut c, 0));
        add_curve_point(&mut c, 60, 50);
        assert_eq!(c.points.len(), 3);
        assert_eq!(c.points[1].temp_c, 60);
        assert!(remove_curve_point(&mut c, 1));
        assert_eq!(c.points.len(), 2);
    }

    #[test]
    fn list_curve_profiles_excludes_auto_and_manual() {
        let mut cfg = default_config();
        cfg.profiles.insert("manual".into(), Profile { mode: FanMode::Custom, linked: false, manual_cpu_pct: Some(50), manual_gpu_pct: Some(50), cpu_curve: None, gpu_curve: None });
        let list = list_curve_profiles(&cfg);
        assert!(!list.contains(&"auto".to_string()));
        assert!(!list.contains(&"manual".to_string()));
        assert!(list.contains(&"gaming".to_string()));
    }

    #[test]
    fn screen_temp_roundtrip() {
        let cl = CurvesLayout::compute(DEFAULT_WIN_W, DEFAULT_WIN_H, false);
        let (x, y) = temp_speed_to_screen(65.0, 50.0, cl.plot);
        let (t, s) = screen_to_temp_speed(x, y, cl.plot);
        assert_eq!(t, 65);
        assert_eq!(s, 50);
    }

    #[test]
    fn nudge_node_respects_bounds() {
        let mut c = default_quiet_curve();
        nudge_node(&mut c, 1, 50, 100);
        assert_eq!(c.points[1].temp_c, 69);
        assert_eq!(c.points[1].speed_pct, 100);
        nudge_node(&mut c, 1, -50, -150);
        assert_eq!(c.points[1].temp_c, 41);
        assert_eq!(c.points[1].speed_pct, 0);
    }
}
