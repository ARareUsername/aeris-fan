use crate::detector::GameDetector;
use crate::ipc;
use fan_core::acer_wmi::AcerWmiBackend;
use fan_core::config as cfg_store;
use fan_core::curve::CurveEvaluator;
use fan_core::{
    Config, FanBackend, FanCurve, FanMode, IpcRequest, IpcResponse, PowerSource, SensorSnapshot,
    ServiceState, SERVICE_NAME,
};
use std::ffi::OsString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_service::define_windows_service;
use windows_service::service::{
    PowerEventParam, ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl,
    ServiceExitCode, ServiceInfo, ServiceStartType, ServiceState as WinServiceState, ServiceStatus,
    ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_dispatcher;
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

define_windows_service!(ffi_service_main, service_main);

enum ManualTarget {
    Profile(String),
    FixedSpeed { cpu_pct: u8, gpu_pct: u8 },
}

struct TestPreview {
    cpu_curve: FanCurve,
    gpu_curve: FanCurve,
    linked: bool,
    until: Instant,
}

struct RuntimeState {
    config: Config,
    state: ServiceState,
    manual: Option<ManualTarget>,
    test_preview: Option<TestPreview>,
    needs_reapply: bool,
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn read_power_source() -> PowerSource {
    let mut sps = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut sps) }.is_ok() && sps.ACLineStatus == 1 {
        PowerSource::Ac
    } else {
        PowerSource::Battery
    }
}

fn write_state_atomic(state: &ServiceState) {
    let path = fan_core::state_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    if let Ok(json) = serde_json::to_vec(state) {
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

fn handle_ipc(req: IpcRequest, shared: &Arc<Mutex<RuntimeState>>) -> IpcResponse {
    let mut rt = match shared.lock() {
        Ok(g) => g,
        Err(_) => {
            return IpcResponse::Error {
                message: "service state lock poisoned".into(),
            }
        }
    };

    match req {
        IpcRequest::GetState => IpcResponse::Ok {
            state: Some(rt.state.clone()),
            config: None,
        },
        IpcRequest::GetConfig => IpcResponse::Ok {
            state: None,
            config: Some(rt.config.clone()),
        },
        IpcRequest::SetProfile { name, manual } => {
            if !rt.config.profiles.contains_key(&name) {
                return IpcResponse::Error {
                    message: format!("unknown profile '{name}'"),
                };
            }
            if manual {
                rt.manual = Some(ManualTarget::Profile(name.clone()));
            } else {
                rt.manual = None;
            }
            rt.state.active_profile = name;
            rt.state.manual_override = manual;
            rt.needs_reapply = true;
            IpcResponse::Ok {
                state: Some(rt.state.clone()),
                config: None,
            }
        }
        IpcRequest::SetManualSpeed { cpu_pct, gpu_pct } => {
            let c = cpu_pct.clamp(0, 100);
            let g = gpu_pct.clamp(0, 100);
            rt.manual = Some(ManualTarget::FixedSpeed {
                cpu_pct: c,
                gpu_pct: g,
            });
            rt.state.active_profile = "manual".into();
            rt.state.mode = FanMode::Custom;
            rt.state.target_cpu_pct = c;
            rt.state.target_gpu_pct = g;
            rt.state.manual_override = true;
            rt.needs_reapply = true;
            IpcResponse::Ok {
                state: Some(rt.state.clone()),
                config: None,
            }
        }
        IpcRequest::ClearManualOverride => {
            rt.manual = None;
            rt.state.manual_override = false;
            rt.needs_reapply = true;
            IpcResponse::Ok {
                state: Some(rt.state.clone()),
                config: None,
            }
        }
        IpcRequest::TestCurve {
            cpu_curve,
            gpu_curve,
            linked,
            duration_secs,
        } => {
            let dur = duration_secs.max(1);
            rt.test_preview = Some(TestPreview {
                cpu_curve,
                gpu_curve,
                linked,
                until: Instant::now() + Duration::from_secs(dur as u64),
            });
            rt.state.test_preview_remaining_secs = dur;
            rt.needs_reapply = true;
            IpcResponse::Ok {
                state: Some(rt.state.clone()),
                config: None,
            }
        }
        IpcRequest::StopTestCurve => {
            rt.test_preview = None;
            rt.state.test_preview_remaining_secs = 0;
            rt.needs_reapply = true;
            IpcResponse::Ok {
                state: Some(rt.state.clone()),
                config: None,
            }
        }
        IpcRequest::SaveConfig { config } => {
            if let Err(e) = cfg_store::save_atomic(&fan_core::config_path(), &config) {
                return IpcResponse::Error { message: e };
            }
            rt.config = config.clone();
            rt.state.auto_clear_manual_on_game_exit = config.auto_clear_manual_on_game_exit;
            rt.needs_reapply = true;
            IpcResponse::Ok {
                state: Some(rt.state.clone()),
                config: Some(config),
            }
        }
        IpcRequest::SetAutoClearManual { enabled } => {
            let mut next = rt.config.clone();
            next.auto_clear_manual_on_game_exit = enabled;
            if let Err(e) = cfg_store::save_atomic(&fan_core::config_path(), &next) {
                return IpcResponse::Error { message: e };
            }
            rt.config = next;
            rt.state.auto_clear_manual_on_game_exit = enabled;
            IpcResponse::Ok {
                state: Some(rt.state.clone()),
                config: None,
            }
        }
    }
}

fn eval_curve(
    eval: &mut CurveEvaluator,
    cpu_curve: Option<&FanCurve>,
    gpu_curve: Option<&FanCurve>,
    linked: bool,
    sensors: SensorSnapshot,
    hysteresis_c: u8,
    max_step: u8,
) -> (u8, u8) {
    let empty = FanCurve { points: Vec::new() };
    let cpu_c = cpu_curve.unwrap_or(&empty);
    let gpu_c = gpu_curve.unwrap_or(cpu_c);
    eval.evaluate_curves(
        cpu_c,
        gpu_c,
        linked,
        sensors.cpu_temp_c,
        sensors.gpu_temp_c,
        hysteresis_c,
        max_step,
    )
}

fn install_failsafe_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(mut backend) = AcerWmiBackend::connect() {
            let _ = backend.restore_failsafe();
        }
        prev(info);
    }));
}

fn run_loop(shutdown: Arc<AtomicBool>, wake_reapply: Arc<AtomicBool>) -> Result<(), String> {
    install_failsafe_panic_hook();
    // Clean up leftover binary from an in-place update.
    let _ = std::fs::remove_file(installed_exe_path().with_extension("exe.old"));

    let cfg = cfg_store::load_or_default(&fan_core::config_path()).unwrap_or_else(|e| {
        eprintln!("config load warning ({e}); using defaults");
        Config::default()
    });
    let mut backend = AcerWmiBackend::connect()?;
    let mut detector = GameDetector::new();
    let mut eval = CurveEvaluator::new();

    let initial_state = ServiceState {
        active_profile: cfg.ac_profile.clone(),
        mode: FanMode::Auto,
        target_cpu_pct: 0,
        target_gpu_pct: 0,
        sensors: SensorSnapshot::default(),
        power_source: read_power_source(),
        active_game: None,
        cooldown_remaining_secs: 0,
        manual_override: false,
        test_preview_remaining_secs: 0,
        auto_clear_manual_on_game_exit: cfg.auto_clear_manual_on_game_exit,
        updated_epoch_secs: now_epoch_secs(),
    };

    let shared = Arc::new(Mutex::new(RuntimeState {
        config: cfg,
        state: initial_state,
        manual: None,
        test_preview: None,
        needs_reapply: true,
    }));

    let ipc_shared = shared.clone();
    ipc::spawn_server(
        Arc::new(move |req| handle_ipc(req, &ipc_shared)),
        shutdown.clone(),
    );

    let mut last_mode: Option<FanMode> = None;
    let mut last_speeds: Option<(u8, u8)> = None;
    let mut consecutive_errors = 0u32;
    let mut last_epoch = now_epoch_secs();

    while !shutdown.load(Ordering::Relaxed) {
        let now_epoch = now_epoch_secs();
        let jumped = now_epoch.saturating_sub(last_epoch) > 5;
        last_epoch = now_epoch;
        if jumped || wake_reapply.swap(false, Ordering::Relaxed) {
            if let Ok(mut rt) = shared.lock() {
                rt.needs_reapply = true;
            }
        }

        let sensors = match backend.read_sensors() {
            Ok(s) => {
                consecutive_errors = 0;
                s
            }
            Err(e) => {
                consecutive_errors += 1;
                eprintln!("sensor read error ({consecutive_errors}): {e}");
                if consecutive_errors >= 5 {
                    let _ = backend.restore_failsafe();
                    last_mode = Some(FanMode::Auto);
                    last_speeds = None;
                }
                std::thread::sleep(Duration::from_millis(1000));
                continue;
            }
        };

        let power = read_power_source();
        let poll_ms;
        let state_snapshot;
        let apply_plan: Option<(FanMode, u8, u8, bool)>;

        {
            let Ok(mut rt) = shared.lock() else {
                break;
            };
            poll_ms = rt.config.poll_interval_ms.clamp(250, 5000);
            let det = detector.update(power, sensors.gpu_temp_c, &rt.config.game_detection);

            if det.game_just_exited && rt.config.auto_clear_manual_on_game_exit {
                rt.manual = None;
                rt.needs_reapply = true;
            }

            let now = Instant::now();
            if rt.test_preview.as_ref().is_some_and(|t| now >= t.until) {
                rt.test_preview = None;
                rt.needs_reapply = true;
            }

            let hysteresis = rt.config.hysteresis_c;
            let max_step = rt.config.max_ramp_step_pct;

            let (profile_name, mode, cpu_pct, gpu_pct, test_rem, is_manual) =
                if let Some(preview) = rt.test_preview.as_ref() {
                    let rem = preview.until.saturating_duration_since(now);
                    let rem_secs = rem.as_secs() as u32 + u32::from(rem.subsec_nanos() > 0);
                    let (c, g) = eval_curve(
                        &mut eval,
                        Some(&preview.cpu_curve),
                        Some(&preview.gpu_curve),
                        preview.linked,
                        sensors,
                        hysteresis,
                        max_step,
                    );
                    ("preview".to_string(), FanMode::Custom, c, g, rem_secs, false)
                } else {
                    let is_manual = rt.manual.is_some();
                    match &rt.manual {
                        Some(ManualTarget::FixedSpeed { cpu_pct, gpu_pct }) => (
                            "manual".to_string(),
                            FanMode::Custom,
                            *cpu_pct,
                            *gpu_pct,
                            0,
                            true,
                        ),
                        other => {
                            let target_name = match other {
                                Some(ManualTarget::Profile(p)) => p.clone(),
                                _ if power == PowerSource::Ac => det
                                    .profile
                                    .clone()
                                    .unwrap_or_else(|| rt.config.ac_profile.clone()),
                                _ => rt.config.battery_profile.clone(),
                            };
                            let (mode, c, g) = match rt.config.profiles.get(&target_name) {
                                Some(prof) => match prof.mode {
                                    FanMode::Auto => (FanMode::Auto, 0, 0),
                                    FanMode::Max => (FanMode::Max, 100, 100),
                                    FanMode::Custom => {
                                        if prof.manual_cpu_pct.is_some()
                                            || prof.manual_gpu_pct.is_some()
                                        {
                                            let c = prof.manual_cpu_pct.unwrap_or(50).clamp(0, 100);
                                            let g = prof.manual_gpu_pct.unwrap_or(c).clamp(0, 100);
                                            (FanMode::Custom, c, g)
                                        } else {
                                            let (c, g) = eval_curve(
                                                &mut eval,
                                                prof.cpu_curve.as_ref(),
                                                prof.gpu_curve.as_ref(),
                                                prof.linked,
                                                sensors,
                                                hysteresis,
                                                max_step,
                                            );
                                            (FanMode::Custom, c, g)
                                        }
                                    }
                                },
                                None => (FanMode::Auto, 0, 0),
                            };
                            (target_name, mode, c, g, 0, is_manual)
                        }
                    }
                };

            let reapply = rt.needs_reapply;
            rt.needs_reapply = false;
            apply_plan = Some((mode, cpu_pct, gpu_pct, reapply));

            rt.state = ServiceState {
                active_profile: profile_name,
                mode,
                target_cpu_pct: cpu_pct,
                target_gpu_pct: gpu_pct,
                sensors,
                power_source: power,
                active_game: det.active_game,
                cooldown_remaining_secs: det.cooldown_remaining_secs,
                manual_override: is_manual,
                test_preview_remaining_secs: test_rem,
                auto_clear_manual_on_game_exit: rt.config.auto_clear_manual_on_game_exit,
                updated_epoch_secs: now_epoch,
            };
            state_snapshot = rt.state.clone();
        }

        if let Some((mode, cpu_pct, gpu_pct, reapply)) = apply_plan {
            if reapply || last_mode != Some(mode) {
                if backend.set_mode(mode).is_ok() {
                    last_mode = Some(mode);
                    last_speeds = None;
                }
            }
            if mode == FanMode::Custom && (reapply || last_speeds != Some((cpu_pct, gpu_pct))) {
                if backend.set_fan_speeds(cpu_pct, gpu_pct).is_ok() {
                    last_speeds = Some((cpu_pct, gpu_pct));
                }
            }
        }

        write_state_atomic(&state_snapshot);

        // Sleep in small slices so shutdown is responsive.
        let mut waited = 0u64;
        while waited < poll_ms && !shutdown.load(Ordering::Relaxed) {
            let step = (poll_ms - waited).min(100);
            std::thread::sleep(Duration::from_millis(step));
            waited += step;
        }
    }

    ipc::wake_server();
    let _ = backend.restore_failsafe();
    Ok(())
}

fn service_main(_args: Vec<OsString>) {
    let shutdown = Arc::new(AtomicBool::new(false));
    let wake_reapply = Arc::new(AtomicBool::new(false));

    let stop_flag = shutdown.clone();
    let wake_flag = wake_reapply.clone();
    let status_handle = match service_control_handler::register(SERVICE_NAME, move |control| {
        match control {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                stop_flag.store(true, Ordering::Relaxed);
                ipc::wake_server();
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::PowerEvent(
                PowerEventParam::ResumeAutomatic | PowerEventParam::ResumeSuspend,
            ) => {
                wake_flag.store(true, Ordering::Relaxed);
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        }
    }) {
        Ok(h) => h,
        Err(_) => return,
    };

    let _ = status_handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: WinServiceState::Running,
        controls_accepted: ServiceControlAccept::STOP
            | ServiceControlAccept::SHUTDOWN
            | ServiceControlAccept::POWER_EVENT,
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    });

    let _ = run_loop(shutdown, wake_reapply);

    let _ = status_handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: WinServiceState::Stopped,
        controls_accepted: ServiceControlAccept::empty(),
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    });
}

pub fn run_as_service() -> Result<(), String> {
    service_dispatcher::start(SERVICE_NAME, ffi_service_main)
        .map_err(|e| format!("service dispatcher failed: {e}"))
}

pub fn run_console() -> Result<(), String> {
    let shutdown = Arc::new(AtomicBool::new(false));
    let wake_reapply = Arc::new(AtomicBool::new(false));
    println!("aeris-fan running in console mode (terminate to stop and restore BIOS Auto)...");
    run_loop(shutdown, wake_reapply)
}

pub fn installed_exe_path() -> std::path::PathBuf {
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    std::path::PathBuf::from(pf)
        .join("aeris-fan")
        .join("aeris-fan.exe")
}

pub fn install_service() -> Result<(), String> {
    let current = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
    let target = installed_exe_path();

    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )
    .map_err(|e| format!("open SCM failed (run as Administrator): {e}"))?;

    // Stop existing service before replacing the binary if it is running.
    if let Ok(existing) = manager.open_service(
        SERVICE_NAME,
        ServiceAccess::STOP | ServiceAccess::QUERY_STATUS,
    ) {
        if let Ok(st) = existing.query_status() {
            if st.current_state != WinServiceState::Stopped {
                let _ = existing.stop();
                for _ in 0..25 {
                    std::thread::sleep(Duration::from_millis(200));
                    if existing
                        .query_status()
                        .map(|s| s.current_state == WinServiceState::Stopped)
                        .unwrap_or(false)
                    {
                        break;
                    }
                }
            }
        }
    }

    if current != target {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create install dir failed: {e}"))?;
        }
        // Rename the running binary out of the way so in-place updates succeed even while tray/UI are open.
        let old = target.with_extension("exe.old");
        let _ = std::fs::remove_file(&old);
        if target.exists() {
            let _ = std::fs::rename(&target, &old);
        }
        std::fs::copy(&current, &target)
            .map_err(|e| format!("copy binary to {} failed: {e}", target.display()))?;
    }

    let info = ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from("Aeris Fan Control Service"),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: target.clone(),
        launch_arguments: vec![OsString::from("--service")],
        dependencies: vec![],
        account_name: None, // LocalSystem
        account_password: None,
    };

    let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::START | ServiceAccess::QUERY_STATUS;
    let service = match manager.open_service(SERVICE_NAME, access) {
        Ok(svc) => {
            svc.change_config(&info)
                .map_err(|e| format!("update service config failed: {e}"))?;
            svc
        }
        Err(_) => manager
            .create_service(&info, access)
            .map_err(|e| format!("create service failed: {e}"))?,
    };

    let _ = service.set_description("Aeris Fan Control Service");
    let _ = service.start(&[OsString::new()][..0]);

    // Register Start Menu shortcut + Windows "Installed Apps" entry (with exact size & Uninstall).
    if let Err(e) = create_shortcut(&start_menu_shortcut_path(), &target) {
        eprintln!("warning: create Start Menu shortcut failed: {e}");
    }
    if let Err(e) = register_uninstall_entry(&target) {
        eprintln!("warning: register Installed Apps entry failed: {e}");
    }

    println!(
        "Installed and started Windows Service '{SERVICE_NAME}' ({}).",
        target.display()
    );
    Ok(())
}

pub fn start_menu_shortcut_path() -> std::path::PathBuf {
    let pd = std::env::var("PROGRAMDATA").unwrap_or_else(|_| r"C:\ProgramData".into());
    std::path::PathBuf::from(pd)
        .join(r"Microsoft\Windows\Start Menu\Programs\Aeris Fan.lnk")
}

pub fn desktop_shortcut_path() -> std::path::PathBuf {
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| r"C:\Users\Public".into());
    std::path::PathBuf::from(home).join(r"Desktop\Aeris Fan.lnk")
}

pub fn is_desktop_shortcut_enabled() -> bool {
    desktop_shortcut_path().exists()
}

pub fn set_desktop_shortcut(enabled: bool) -> Result<(), String> {
    let lnk = desktop_shortcut_path();
    if enabled {
        let exe = if installed_exe_path().exists() {
            installed_exe_path()
        } else {
            std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?
        };
        create_shortcut(&lnk, &exe)
    } else {
        if lnk.exists() {
            std::fs::remove_file(&lnk).map_err(|e| format!("remove shortcut failed: {e}"))?;
        }
        Ok(())
    }
}

fn create_shortcut(lnk_path: &std::path::Path, target_exe: &std::path::Path) -> Result<(), String> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    if let Some(parent) = lnk_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("CoCreateInstance(ShellLink): {e}"))?;
        let target_h = HSTRING::from(target_exe.as_os_str());
        link.SetPath(&target_h)
            .map_err(|e| format!("SetPath: {e}"))?;
        if let Some(dir) = target_exe.parent() {
            let dir_h = HSTRING::from(dir.as_os_str());
            let _ = link.SetWorkingDirectory(&dir_h);
        }
        let desc = HSTRING::from("Aeris Fan Control");
        let _ = link.SetDescription(&desc);
        let _ = link.SetIconLocation(&target_h, 0);

        let pf: IPersistFile = link
            .cast()
            .map_err(|e| format!("cast IPersistFile: {e}"))?;
        let lnk_h = HSTRING::from(lnk_path.as_os_str());
        pf.Save(&lnk_h, true)
            .map_err(|e| format!("IPersistFile::Save: {e}"))?;
    }
    Ok(())
}

fn register_uninstall_entry(target_exe: &std::path::Path) -> Result<(), String> {
    use windows::core::{w, HSTRING};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_WRITE,
        REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    let mut hkey = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\aeris-fan"),
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .ok()
        .map_err(|e| format!("RegCreateKeyExW Uninstall: {e}"))?;
    }

    let set_sz = |name: windows::core::PCWSTR, val: &str| {
        let wide: Vec<u16> = HSTRING::from(val).as_wide().iter().copied().chain(Some(0)).collect();
        let bytes = unsafe {
            std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2)
        };
        unsafe {
            let _ = RegSetValueExW(hkey, name, 0, REG_SZ, Some(bytes));
        }
    };
    let set_dword = |name: windows::core::PCWSTR, val: u32| {
        let bytes = val.to_le_bytes();
        unsafe {
            let _ = RegSetValueExW(hkey, name, 0, REG_DWORD, Some(&bytes));
        }
    };

    let exe_str = target_exe.display().to_string();
    let dir_str = target_exe
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let size_kb = std::fs::metadata(target_exe)
        .map(|m| ((m.len() + 1023) / 1024) as u32)
        .unwrap_or(790)
        .max(1);

    set_sz(w!("DisplayName"), "Aeris Fan");
    set_sz(w!("DisplayVersion"), env!("CARGO_PKG_VERSION"));
    set_sz(w!("Publisher"), "aeris-fan");
    set_sz(w!("InstallLocation"), &dir_str);
    set_sz(w!("DisplayIcon"), &format!("{exe_str},0"));
    set_sz(w!("UninstallString"), &format!("\"{exe_str}\" uninstall"));
    set_dword(w!("EstimatedSize"), size_kb);
    set_dword(w!("NoModify"), 1);
    set_dword(w!("NoRepair"), 1);

    unsafe {
        let _ = RegCloseKey(hkey);
    }
    Ok(())
}

fn unregister_uninstall_entry() {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegDeleteKeyW, HKEY_LOCAL_MACHINE};
    unsafe {
        let _ = RegDeleteKeyW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\aeris-fan"),
        );
    }
}

pub fn is_autostart_enabled() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let mut size: u32 = 0;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            w!("aeris-fan"),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
        .is_ok()
            && size > 2
    }
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    use windows::core::{w, HSTRING};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_SZ,
    };
    let mut hkey = HKEY::default();
    unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
        .ok()
        .map_err(|e| format!("open Run key failed: {e}"))?;
    }

    let result = if enabled {
        let exe = if installed_exe_path().exists() {
            installed_exe_path()
        } else {
            std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?
        };
        let cmd = format!("\"{}\" --tray", exe.display());
        let wide: Vec<u16> = HSTRING::from(&cmd).as_wide().iter().copied().chain(Some(0)).collect();
        let bytes = unsafe {
            std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2)
        };
        unsafe {
            RegSetValueExW(hkey, w!("aeris-fan"), 0, REG_SZ, Some(bytes))
                .ok()
                .map_err(|e| format!("set autostart failed: {e}"))
        }
    } else {
        unsafe {
            let _ = RegDeleteValueW(hkey, w!("aeris-fan"));
        }
        Ok(())
    };

    unsafe {
        let _ = RegCloseKey(hkey);
    }
    result
}

pub fn trigger_elevated_action(arg: &str) -> Result<(), String> {
    use windows::core::{w, HSTRING};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
    let exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
    let exe_h = HSTRING::from(exe.as_os_str());
    let arg_h = HSTRING::from(arg);
    let ret = unsafe {
        ShellExecuteW(None, w!("runas"), &exe_h, &arg_h, None, SW_HIDE)
    };
    if (ret.0 as isize) <= 32 {
        Err("UAC elevation cancelled or failed".into())
    } else {
        Ok(())
    }
}

pub fn uninstall_service() -> Result<(), String> {
    if let Ok(manager) =
        ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
    {
        if let Ok(service) = manager.open_service(
            SERVICE_NAME,
            ServiceAccess::STOP | ServiceAccess::DELETE | ServiceAccess::QUERY_STATUS,
        ) {
            if let Ok(status) = service.query_status() {
                if status.current_state != WinServiceState::Stopped {
                    let _ = service.stop();
                    for _ in 0..25 {
                        std::thread::sleep(Duration::from_millis(200));
                        if let Ok(s) = service.query_status() {
                            if s.current_state == WinServiceState::Stopped {
                                break;
                            }
                        }
                    }
                }
            }
            let _ = service.delete();
        }
    }

    let _ = set_autostart(false);
    let _ = std::fs::remove_file(start_menu_shortcut_path());
    let _ = std::fs::remove_file(desktop_shortcut_path());
    unregister_uninstall_entry();

    // Schedule removal of the installed Program Files directory after this process exits.
    let installed = installed_exe_path();
    if let Some(dir) = installed.parent() {
        if dir.exists() {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let _ = std::process::Command::new("cmd")
                .args([
                    "/C",
                    &format!(
                        "ping 127.0.0.1 -n 3 >nul & rmdir /s /q \"{}\"",
                        dir.display()
                    ),
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
    }

    println!("Uninstalled '{SERVICE_NAME}', shortcuts, and Installed Apps entry.");
    Ok(())
}
