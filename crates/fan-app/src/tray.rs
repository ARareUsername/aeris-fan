use fan_core::{IpcRequest, IpcResponse, PowerSource, ServiceState};
use std::process::Command;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos,
    GetMessageW, GetWindowLongPtrW, KillTimer, PostMessageW, PostQuitMessage, RegisterClassW,
    SetForegroundWindow, SetMenuDefaultItem, SetTimer, SetWindowLongPtrW, ShowWindow,
    TrackPopupMenuEx, TranslateMessage, GWLP_USERDATA, HICON, ICONINFO, MF_CHECKED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, SW_RESTORE, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONDBLCLK,
    WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};

const WM_TRAYICON: u32 = WM_APP + 1;
const TIMER_POLL: usize = 1;
const POLL_INTERVAL_MS: u32 = 2000;
const TRAY_ICON_ID: u32 = 1;

const ID_OPEN_FLYOUT: usize = 1000;
const ID_OPEN_UI: usize = 1001;
const ID_CLEAR_MANUAL: usize = 1006;
const ID_AUTO_CLEAR: usize = 1007;
const ID_EXIT: usize = 1008;
const ID_PROFILE_MANUAL: usize = 1009;
const ID_PROFILE_BASE: usize = 2000;

const FLYOUT_CLASS_NAME: PCWSTR = w!("AerisFanFlyoutWindow");
const UI_CLASS_NAME: PCWSTR = w!("AerisFanUiWindow");
const TRAY_CLASS_NAME: PCWSTR = w!("AerisFanTrayWindow");

struct TrayState {
    nid: NOTIFYICONDATAW,
    hicon: HICON,
    last_state: Option<ServiceState>,
    menu_profiles: Vec<String>,
}

pub fn run_tray() -> Result<(), String> {
    unsafe {
        if let Ok(existing) = FindWindowW(TRAY_CLASS_NAME, None) {
            if !existing.0.is_null() {
                return Ok(());
            }
        }
        let hinstance = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;

        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_wndproc),
            hInstance: hinstance.into(),
            lpszClassName: TRAY_CLASS_NAME,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            TRAY_CLASS_NAME,
            w!("aeris-fan tray"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            HWND::default(),
            None,
            hinstance,
            None,
        )
        .map_err(|e| format!("CreateWindowExW: {e}"))?;

        let hicon = create_fan_icon()?;
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAYICON,
            hIcon: hicon,
            ..Default::default()
        };
        write_tip(&mut nid, "aeris-fan | Starting...");

        if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
            let _ = DestroyIcon(hicon);
            let _ = DestroyWindow(hwnd);
            return Err("Shell_NotifyIconW(NIM_ADD) failed".into());
        }

        let state = Box::new(TrayState {
            nid,
            hicon,
            last_state: None,
            menu_profiles: Vec::new(),
        });
        let state_ptr = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);

        // Initial poll right away, then every 2s.
        update_tooltip(&mut *state_ptr);
        SetTimer(hwnd, TIMER_POLL, POLL_INTERVAL_MS, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        Ok(())
    }
}

unsafe extern "system" fn tray_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER if wparam.0 == TIMER_POLL => {
            if let Some(state) = get_state(hwnd) {
                update_tooltip(state);
            }
            LRESULT(0)
        }
        WM_TRAYICON => {
            let event = (lparam.0 & 0xFFFF) as u32;
            match event {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    toggle_flyout();
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    if let Some(state) = get_state(hwnd) {
                        show_context_menu(hwnd, state);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            handle_command(hwnd, id);
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_POLL);
            let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayState;
            if !raw.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let state = Box::from_raw(raw);
                let _ = Shell_NotifyIconW(NIM_DELETE, &state.nid);
                let _ = DestroyIcon(state.hicon);
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn get_state<'a>(hwnd: HWND) -> Option<&'a mut TrayState> {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayState;
    if raw.is_null() {
        None
    } else {
        Some(&mut *raw)
    }
}

unsafe fn update_tooltip(state: &mut TrayState) {
    let fetched = match crate::ipc::send_request(&IpcRequest::GetState) {
        Ok(IpcResponse::Ok {
            state: Some(st), ..
        }) => Some(st),
        _ => None,
    };
    let text = format_tooltip(fetched.as_ref());
    state.last_state = fetched;
    write_tip(&mut state.nid, &text);
    state.nid.uFlags = NIF_TIP;
    let _ = Shell_NotifyIconW(NIM_MODIFY, &state.nid);
}

unsafe fn handle_command(hwnd: HWND, id: usize) {
    match id {
        ID_OPEN_FLYOUT => toggle_flyout(),
        ID_OPEN_UI | ID_PROFILE_MANUAL => open_or_focus_ui(),
        ID_CLEAR_MANUAL => {
            let _ = crate::ipc::send_request(&IpcRequest::ClearManualOverride);
            if let Some(state) = get_state(hwnd) {
                update_tooltip(state);
            }
        }
        ID_AUTO_CLEAR => {
            let current = get_state(hwnd)
                .and_then(|s| s.last_state.as_ref())
                .map(|s| s.auto_clear_manual_on_game_exit)
                .unwrap_or(true);
            let _ = crate::ipc::send_request(&IpcRequest::SetAutoClearManual { enabled: !current });
            if let Some(state) = get_state(hwnd) {
                update_tooltip(state);
            }
        }
        ID_EXIT => {
            let _ = DestroyWindow(hwnd);
        }
        id if id >= ID_PROFILE_BASE => {
            let idx = id - ID_PROFILE_BASE;
            let profile_name = get_state(hwnd).and_then(|s| s.menu_profiles.get(idx).cloned());
            if let Some(name) = profile_name {
                send_profile(hwnd, &name);
            }
        }
        _ => {}
    }
}

unsafe fn send_profile(hwnd: HWND, name: &str) {
    let _ = crate::ipc::send_request(&IpcRequest::SetProfile {
        name: name.to_string(),
        manual: true,
    });
    if let Some(state) = get_state(hwnd) {
        update_tooltip(state);
    }
}

unsafe fn show_context_menu(hwnd: HWND, state: &mut TrayState) {
    // Refresh right before showing menu so checkmarks reflect latest daemon state.
    update_tooltip(state);

    let Ok(hmenu) = CreatePopupMenu() else {
        return;
    };

    let _ = AppendMenuW(hmenu, MF_STRING, ID_OPEN_FLYOUT, w!("Quick Controls"));
    let _ = SetMenuDefaultItem(hmenu, ID_OPEN_FLYOUT as u32, 0);
    let _ = AppendMenuW(hmenu, MF_STRING, ID_OPEN_UI, w!("Edit Curves & Settings"));
    let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);

    let active_profile = state
        .last_state
        .as_ref()
        .map(|s| s.active_profile.to_ascii_lowercase())
        .unwrap_or_default();
    let online = state.last_state.is_some();

    // Build dynamic profile list: Auto + all custom profiles from daemon config.
    let mut profiles: Vec<String> = vec!["auto".into()];
    if let Ok(IpcResponse::Ok {
        config: Some(cfg), ..
    }) = crate::ipc::send_request(&IpcRequest::GetConfig)
    {
        for name in cfg.profiles.keys() {
            let lower = name.to_ascii_lowercase();
            if lower != "auto" && lower != "manual" && !profiles.iter().any(|p| p == &lower) {
                profiles.push(lower);
            }
        }
    } else {
        for fallback in ["quiet", "gaming", "max"] {
            profiles.push(fallback.into());
        }
    }
    state.menu_profiles = profiles.clone();

    for (idx, key) in profiles.iter().enumerate() {
        let mut flags = MF_STRING;
        if active_profile == *key {
            flags |= MF_CHECKED;
        }
        if !online {
            flags |= MF_GRAYED;
        }
        let display = profile_display_name(key);
        let mut wide: Vec<u16> = display.encode_utf16().collect();
        wide.push(0);
        let _ = AppendMenuW(hmenu, flags, ID_PROFILE_BASE + idx, PCWSTR(wide.as_ptr()));
    }

    if active_profile == "manual" {
        if let Some(st) = &state.last_state {
            let label = format!("Manual ({}% / {}%)", st.target_cpu_pct, st.target_gpu_pct);
            let mut wide: Vec<u16> = label.encode_utf16().collect();
            wide.push(0);
            let _ = AppendMenuW(
                hmenu,
                MF_STRING | MF_CHECKED,
                ID_PROFILE_MANUAL,
                PCWSTR(wide.as_ptr()),
            );
        }
    }

    let manual = state
        .last_state
        .as_ref()
        .map(|s| s.manual_override)
        .unwrap_or(false);
    let clear_flags = if online && manual {
        MF_STRING
    } else {
        MF_STRING | MF_GRAYED
    };
    let _ = AppendMenuW(hmenu, clear_flags, ID_CLEAR_MANUAL, w!("Clear Manual Override"));

    let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);

    let auto_clear = state
        .last_state
        .as_ref()
        .map(|s| s.auto_clear_manual_on_game_exit)
        .unwrap_or(false);
    let mut ac_flags = MF_STRING | if auto_clear { MF_CHECKED } else { MF_UNCHECKED };
    if !online {
        ac_flags |= MF_GRAYED;
    }
    let _ = AppendMenuW(
        hmenu,
        ac_flags,
        ID_AUTO_CLEAR,
        w!("Auto-clear manual on game exit"),
    );

    let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(hmenu, MF_STRING, ID_EXIT, w!("Exit Tray"));

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    // Required by Win32 so clicking outside the popup menu dismisses it properly.
    let _ = SetForegroundWindow(hwnd);
    let _ = TrackPopupMenuEx(
        hmenu,
        (TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON).0,
        pt.x,
        pt.y,
        hwnd,
        None,
    );
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(hmenu);
}

unsafe fn toggle_flyout() {
    if let Ok(hwnd) = FindWindowW(FLYOUT_CLASS_NAME, None) {
        if !hwnd.0.is_null() {
            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            return;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new(exe)
            .arg("--flyout")
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

unsafe fn open_or_focus_ui() {
    if let Ok(hwnd) = FindWindowW(UI_CLASS_NAME, None) {
        if !hwnd.0.is_null() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
            return;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new(exe)
            .arg("--ui")
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

/// Synthesizes a minimal 16x16 monochrome white fan icon in memory (no external .ico file).
unsafe fn create_fan_icon() -> Result<HICON, String> {
    const SIZE: i32 = 16;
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
        bmiColors: [Default::default(); 1],
    };

    let mut bits_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
    let hbm_color: HBITMAP = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
        .map_err(|e| format!("CreateDIBSection: {e}"))?;
    if bits_ptr.is_null() {
        let _ = DeleteObject(HGDIOBJ(hbm_color.0));
        return Err("CreateDIBSection returned null buffer".into());
    }

    let pixels = std::slice::from_raw_parts_mut(bits_ptr as *mut u32, (SIZE * SIZE) as usize);
    let cx = 7.5_f32;
    let cy = 7.5_f32;

    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let r = (dx * dx + dy * dy).sqrt();
            let angle = dy.atan2(dx);

            // Subtle outer ring, solid center hub, and 4 curved blades.
            let ring = (1.0 - ((r - 6.7).abs() / 0.9)).clamp(0.0, 1.0) * 0.55;
            let hub = (1.0 - ((r - 1.5) / 0.8)).clamp(0.0, 1.0);
            let blade = if (1.6..=6.2).contains(&r) {
                let swirl = angle - r * 0.24;
                let lobe = (4.0 * swirl).sin();
                ((lobe - 0.12) / 0.35).clamp(0.0, 1.0)
            } else {
                0.0
            };

            let alpha = ring.max(hub).max(blade).clamp(0.0, 1.0);
            let a = (alpha * 255.0).round() as u32;
            // Premultiplied white BGRA (0xAA_RR_GG_BB in little-endian u32).
            pixels[(y * SIZE + x) as usize] = (a << 24) | (a << 16) | (a << 8) | a;
        }
    }

    // Empty AND mask (all zeros = use 32-bit alpha channel).
    let mask_bytes = [0u8; (SIZE * SIZE / 8) as usize];
    let hbm_mask: HBITMAP = CreateBitmap(SIZE, SIZE, 1, 1, Some(mask_bytes.as_ptr() as *const _));

    let icon_info = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: hbm_mask,
        hbmColor: hbm_color,
    };

    let hicon_res = CreateIconIndirect(&icon_info);
    let _ = DeleteObject(HGDIOBJ(hbm_color.0));
    let _ = DeleteObject(HGDIOBJ(hbm_mask.0));
    hicon_res.map_err(|e| format!("CreateIconIndirect: {e}"))
}

fn write_tip(nid: &mut NOTIFYICONDATAW, text: &str) {
    nid.szTip.fill(0);
    let max_len = nid.szTip.len().saturating_sub(1);
    for (i, ch) in text.encode_utf16().take(max_len).enumerate() {
        nid.szTip[i] = ch;
    }
}

fn profile_display_name(name: &str) -> String {
    match name.to_ascii_lowercase().as_str() {
        "auto" => "Auto".into(),
        "quiet" => "Quiet".into(),
        "gaming" => "Gaming".into(),
        "max" => "Max".into(),
        "manual" => "Manual".into(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => "Unknown".into(),
            }
        }
    }
}

fn format_tooltip(state: Option<&ServiceState>) -> String {
    match state {
        Some(st) => {
            let pwr = match st.power_source {
                PowerSource::Ac => "AC",
                PowerSource::Battery => "BAT",
            };
            format!(
                "aeris-fan | {} ({pwr})\nCPU {}°C {} RPM | GPU {}°C {} RPM",
                profile_display_name(&st.active_profile),
                st.sensors.cpu_temp_c,
                st.sensors.cpu_rpm,
                st.sensors.gpu_temp_c,
                st.sensors.gpu_rpm,
            )
        }
        None => "aeris-fan | Service offline".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fan_core::{FanMode, SensorSnapshot};

    #[test]
    fn tooltip_offline() {
        assert_eq!(format_tooltip(None), "aeris-fan | Service offline");
    }

    #[test]
    fn tooltip_online_format() {
        let st = ServiceState {
            active_profile: "gaming".into(),
            mode: FanMode::Custom,
            target_cpu_pct: 68,
            target_gpu_pct: 65,
            sensors: SensorSnapshot {
                cpu_temp_c: 68,
                gpu_temp_c: 61,
                sys_temp_c: 45,
                cpu_rpm: 4200,
                gpu_rpm: 4100,
            },
            power_source: PowerSource::Ac,
            active_game: None,
            cooldown_remaining_secs: 0,
            manual_override: false,
            test_preview_remaining_secs: 0,
            auto_clear_manual_on_game_exit: true,
            updated_epoch_secs: 0,
        };
        assert_eq!(
            format_tooltip(Some(&st)),
            "aeris-fan | Gaming (AC)\nCPU 68°C 4200 RPM | GPU 61°C 4100 RPM"
        );
    }

    #[test]
    fn tip_truncation_keeps_null_terminator() {
        let mut nid = NOTIFYICONDATAW::default();
        let long = "x".repeat(200);
        write_tip(&mut nid, &long);
        assert_eq!(nid.szTip[nid.szTip.len() - 1], 0);
        assert_eq!(nid.szTip[nid.szTip.len() - 2], b'x' as u16);
    }
}
