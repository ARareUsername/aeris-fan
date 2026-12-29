use fan_core::{GameDetectionConfig, PowerSource};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{BSTR, PWSTR, VARIANT};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, WbemLocator, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectionResult {
    pub active_game: Option<String>,
    pub profile: Option<String>,
    pub cooldown_remaining_secs: u32,
    pub game_just_exited: bool,
}

#[derive(Debug, Clone)]
struct ActiveProcess {
    exe_name: String,
    full_path: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct DetectionStateMachine {
    was_in_game: bool,
    last_profile: Option<String>,
    cooldown_until: Option<Instant>,
    dgpu_hot_since: Option<Instant>,
}

impl DetectionStateMachine {
    fn step(
        &mut self,
        active_game: Option<(String, String)>,
        power: PowerSource,
        gpu_temp_c: u16,
        cfg: &GameDetectionConfig,
        now: Instant,
    ) -> DetectionResult {
        if !cfg.enabled {
            self.was_in_game = false;
            self.last_profile = None;
            self.cooldown_until = None;
            self.dgpu_hot_since = None;
            return DetectionResult {
                active_game: None,
                profile: None,
                cooldown_remaining_secs: 0,
                game_just_exited: false,
            };
        }

        // Optional dGPU sustained-load fallback when on AC.
        let mut dgpu_active = false;
        if cfg.dgpu_fallback_enabled && power == PowerSource::Ac {
            if gpu_temp_c >= cfg.dgpu_fallback_temp_c as u16 {
                let since = *self.dgpu_hot_since.get_or_insert(now);
                if now.duration_since(since) >= Duration::from_secs(cfg.dgpu_fallback_sustain_secs as u64)
                {
                    dgpu_active = true;
                }
            } else {
                self.dgpu_hot_since = None;
            }
        } else {
            self.dgpu_hot_since = None;
        }

        let effective = active_game.or_else(|| {
            if dgpu_active {
                Some(("dgpu-load".into(), cfg.default_profile.clone()))
            } else {
                None
            }
        });

        if let Some((name, profile)) = effective {
            self.was_in_game = true;
            self.last_profile = Some(profile.clone());
            self.cooldown_until = None;
            return DetectionResult {
                active_game: Some(name),
                profile: Some(profile),
                cooldown_remaining_secs: 0,
                game_just_exited: false,
            };
        }

        // No active game right now.
        if self.was_in_game {
            self.was_in_game = false;
            if cfg.cooldown_secs > 0 {
                self.cooldown_until = Some(now + Duration::from_secs(cfg.cooldown_secs as u64));
            } else {
                self.last_profile = None;
                return DetectionResult {
                    active_game: None,
                    profile: None,
                    cooldown_remaining_secs: 0,
                    game_just_exited: true,
                };
            }
        }

        if let Some(until) = self.cooldown_until {
            if now < until {
                let rem = until.duration_since(now);
                let rem_secs = rem.as_secs() as u32 + u32::from(rem.subsec_nanos() > 0);
                return DetectionResult {
                    active_game: None,
                    profile: self.last_profile.clone(),
                    cooldown_remaining_secs: rem_secs,
                    game_just_exited: false,
                };
            }
            self.cooldown_until = None;
            self.last_profile = None;
            return DetectionResult {
                active_game: None,
                profile: None,
                cooldown_remaining_secs: 0,
                game_just_exited: true,
            };
        }

        DetectionResult {
            active_game: None,
            profile: None,
            cooldown_remaining_secs: 0,
            game_just_exited: false,
        }
    }
}

pub fn match_process(
    exe_name: &str,
    full_path: Option<&str>,
    cfg: &GameDetectionConfig,
) -> Option<(String, bool)> {
    if !cfg.enabled {
        return None;
    }
    let lower = exe_name.to_ascii_lowercase();
    if cfg.blocklist.iter().any(|b| b.eq_ignore_ascii_case(&lower)) {
        return None;
    }
    if let Some(profile) = cfg.overrides.get(&lower) {
        return Some((profile.clone(), true));
    }
    if cfg.allowlist.iter().any(|a| a.eq_ignore_ascii_case(&lower)) {
        return Some((cfg.default_profile.clone(), false));
    }
    if let Some(path) = full_path {
        let norm_path = path.replace('/', "\\").to_ascii_lowercase();
        for dir in &cfg.watch_dirs {
            let mut norm_dir = dir.replace('/', "\\").to_ascii_lowercase();
            while norm_dir.ends_with('\\') {
                norm_dir.pop();
            }
            if norm_dir.is_empty() {
                continue;
            }
            let prefix = format!("{norm_dir}\\");
            if norm_path.starts_with(&prefix) || norm_path == norm_dir {
                return Some((cfg.default_profile.clone(), false));
            }
        }
    }
    None
}

fn select_active_game(
    procs: &HashMap<u32, ActiveProcess>,
    cfg: &GameDetectionConfig,
) -> Option<(String, String)> {
    let mut fallback: Option<(String, String)> = None;
    for p in procs.values() {
        if let Some((profile, is_override)) =
            match_process(&p.exe_name, p.full_path.as_deref(), cfg)
        {
            if is_override {
                return Some((p.exe_name.clone(), profile));
            }
            if fallback.is_none() {
                fallback = Some((p.exe_name.clone(), profile));
            }
        }
    }
    fallback
}

fn query_full_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if ok && len > 0 {
            Some(String::from_utf16_lossy(&buf[..len as usize]))
        } else {
            None
        }
    }
}

fn snapshot_processes() -> HashMap<u32, ActiveProcess> {
    let mut map = HashMap::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return map;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let exe_name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                let pid = entry.th32ProcessID;
                let full_path = query_full_path(pid);
                map.insert(
                    pid,
                    ActiveProcess {
                        exe_name,
                        full_path,
                    },
                );
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    map
}

fn variant_u32(obj: &IWbemClassObject, name: &str) -> Option<u32> {
    let mut v = VARIANT::default();
    let prop = BSTR::from(name);
    unsafe { obj.Get(&prop, 0, &mut v, None, None).ok()? };
    u32::try_from(&v)
        .ok()
        .or_else(|| i32::try_from(&v).ok().map(|n| n as u32))
}

fn variant_string(obj: &IWbemClassObject, name: &str) -> Option<String> {
    let mut v = VARIANT::default();
    let prop = BSTR::from(name);
    unsafe { obj.Get(&prop, 0, &mut v, None, None).ok()? };
    BSTR::try_from(&v).ok().map(|b| b.to_string())
}

fn run_wmi_watcher(procs: Arc<Mutex<HashMap<u32, ActiveProcess>>>, shutdown: Arc<AtomicBool>) -> Result<(), String> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|e| format!("CoInitializeEx failed: {e}"))?;
        struct ComGuard;
        impl Drop for ComGuard {
            fn drop(&mut self) {
                unsafe { CoUninitialize() };
            }
        }
        let _guard = ComGuard;

        let locator: IWbemLocator =
            CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("WbemLocator failed: {e}"))?;
        let ns = BSTR::from(r"ROOT\CIMV2");
        let services = locator
            .ConnectServer(&ns, &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)
            .map_err(|e| format!("ConnectServer failed: {e}"))?;

        let _ = CoSetProxyBlanket(
            &services,
            10, // RPC_C_AUTHN_WINNT
            0,  // RPC_C_AUTHZ_NONE
            None,
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        );

        let wql = BSTR::from("WQL");
        let flags =
            WBEM_GENERIC_FLAG_TYPE(WBEM_FLAG_FORWARD_ONLY.0 | WBEM_FLAG_RETURN_IMMEDIATELY.0);
        let start_enum = services
            .ExecNotificationQuery(
                &wql,
                &BSTR::from("SELECT * FROM Win32_ProcessStartTrace"),
                flags,
                None,
            )
            .map_err(|e| format!("StartTrace query failed: {e}"))?;
        let stop_enum = services
            .ExecNotificationQuery(
                &wql,
                &BSTR::from("SELECT * FROM Win32_ProcessStopTrace"),
                flags,
                None,
            )
            .map_err(|e| format!("StopTrace query failed: {e}"))?;

        while !shutdown.load(Ordering::Relaxed) {
            let mut objs = [None; 1];
            let mut returned = 0u32;
            if start_enum.Next(250, &mut objs, &mut returned).is_ok() && returned > 0 {
                if let Some(obj) = objs[0].take() {
                    if let (Some(pid), Some(name)) =
                        (variant_u32(&obj, "ProcessID"), variant_string(&obj, "ProcessName"))
                    {
                        let full_path = query_full_path(pid);
                        if let Ok(mut map) = procs.lock() {
                            map.insert(pid, ActiveProcess { exe_name: name, full_path });
                        }
                    }
                }
            }

            let mut objs = [None; 1];
            let mut returned = 0u32;
            if stop_enum.Next(250, &mut objs, &mut returned).is_ok() && returned > 0 {
                if let Some(obj) = objs[0].take() {
                    if let Some(pid) = variant_u32(&obj, "ProcessID") {
                        if let Ok(mut map) = procs.lock() {
                            map.remove(&pid);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

pub struct GameDetector {
    procs: Arc<Mutex<HashMap<u32, ActiveProcess>>>,
    shutdown: Arc<AtomicBool>,
    sm: DetectionStateMachine,
}

impl GameDetector {
    pub fn new() -> Self {
        let initial = snapshot_processes();
        let procs = Arc::new(Mutex::new(initial));
        let shutdown = Arc::new(AtomicBool::new(false));

        let w_procs = procs.clone();
        let w_stop = shutdown.clone();
        std::thread::Builder::new()
            .name("aeris-detector".into())
            .spawn(move || {
                // Prefer event-driven WMI trace; fall back to 2s snapshot scan when not elevated or blocked.
                if run_wmi_watcher(w_procs.clone(), w_stop.clone()).is_err() {
                    while !w_stop.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_secs(2));
                        if w_stop.load(Ordering::Relaxed) {
                            break;
                        }
                        let snap = snapshot_processes();
                        if let Ok(mut map) = w_procs.lock() {
                            *map = snap;
                        }
                    }
                }
            })
            .ok();

        Self {
            procs,
            shutdown,
            sm: DetectionStateMachine::default(),
        }
    }

    pub fn update(
        &mut self,
        power: PowerSource,
        gpu_temp_c: u16,
        cfg: &GameDetectionConfig,
    ) -> DetectionResult {
        let active = self
            .procs
            .lock()
            .ok()
            .and_then(|map| select_active_game(&map, cfg));
        self.sm.step(active, power, gpu_temp_c, cfg, Instant::now())
    }
}

impl Drop for GameDetector {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_cfg() -> GameDetectionConfig {
        let mut cfg = GameDetectionConfig::default();
        cfg.watch_dirs = vec![r"C:\Games".into(), r"D:\SteamLibrary\steamapps\common".into()];
        cfg.allowlist = vec!["javaw.exe".into()];
        cfg.blocklist = vec!["crashhandler.exe".into(), "steam.exe".into()];
        cfg.default_profile = "gaming".into();
        cfg.overrides.insert("huntgame.exe".into(), "hunt".into());
        cfg.cooldown_secs = 45;
        cfg
    }

    #[test]
    fn matches_watch_dirs_case_insensitive_with_boundary() {
        let cfg = test_cfg();
        assert_eq!(
            match_process("Game.exe", Some(r"c:\games\MyGame\game.exe"), &cfg),
            Some(("gaming".into(), false))
        );
        assert_eq!(
            match_process("Game.exe", Some(r"C:\GamesExtra\game.exe"), &cfg),
            None
        );
    }

    #[test]
    fn allowlist_and_blocklist_precedence() {
        let cfg = test_cfg();
        assert_eq!(
            match_process("javaw.exe", Some(r"C:\Other\javaw.exe"), &cfg),
            Some(("gaming".into(), false))
        );
        assert_eq!(
            match_process("CrashHandler.exe", Some(r"C:\Games\CrashHandler.exe"), &cfg),
            None
        );
    }

    #[test]
    fn override_wins_over_default_profile() {
        let cfg = test_cfg();
        let mut procs = HashMap::new();
        procs.insert(
            1,
            ActiveProcess {
                exe_name: "other.exe".into(),
                full_path: Some(r"C:\Games\other.exe".into()),
            },
        );
        procs.insert(
            2,
            ActiveProcess {
                exe_name: "HuntGame.exe".into(),
                full_path: Some(r"C:\Games\HuntGame.exe".into()),
            },
        );
        let picked = select_active_game(&procs, &cfg);
        assert_eq!(picked, Some(("HuntGame.exe".into(), "hunt".into())));
    }

    #[test]
    fn cooldown_counts_down_and_fires_exit_once() {
        let cfg = test_cfg();
        let mut sm = DetectionStateMachine::default();
        let t0 = Instant::now();

        let r1 = sm.step(Some(("game.exe".into(), "gaming".into())), PowerSource::Ac, 50, &cfg, t0);
        assert_eq!(r1.active_game.as_deref(), Some("game.exe"));
        assert_eq!(r1.profile.as_deref(), Some("gaming"));
        assert!(!r1.game_just_exited);

        let r2 = sm.step(None, PowerSource::Ac, 50, &cfg, t0 + Duration::from_secs(10));
        assert_eq!(r2.active_game, None);
        assert_eq!(r2.profile.as_deref(), Some("gaming"));
        assert_eq!(r2.cooldown_remaining_secs, 45);
        assert!(!r2.game_just_exited);

        let r3 = sm.step(None, PowerSource::Ac, 50, &cfg, t0 + Duration::from_secs(30));
        assert_eq!(r3.cooldown_remaining_secs, 25);
        assert!(!r3.game_just_exited);

        let r4 = sm.step(None, PowerSource::Ac, 50, &cfg, t0 + Duration::from_secs(56));
        assert_eq!(r4.profile, None);
        assert_eq!(r4.cooldown_remaining_secs, 0);
        assert!(r4.game_just_exited);

        let r5 = sm.step(None, PowerSource::Ac, 50, &cfg, t0 + Duration::from_secs(57));
        assert!(!r5.game_just_exited);
    }

    #[test]
    fn dgpu_fallback_activates_after_sustain_on_ac() {
        let mut cfg = test_cfg();
        cfg.dgpu_fallback_enabled = true;
        cfg.dgpu_fallback_temp_c = 62;
        cfg.dgpu_fallback_sustain_secs = 15;
        let mut sm = DetectionStateMachine::default();
        let t0 = Instant::now();

        let r1 = sm.step(None, PowerSource::Ac, 65, &cfg, t0);
        assert_eq!(r1.profile, None);
        let r2 = sm.step(None, PowerSource::Ac, 65, &cfg, t0 + Duration::from_secs(14));
        assert_eq!(r2.profile, None);
        let r3 = sm.step(None, PowerSource::Ac, 65, &cfg, t0 + Duration::from_secs(15));
        assert_eq!(r3.profile.as_deref(), Some("gaming"));
        assert_eq!(r3.active_game.as_deref(), Some("dgpu-load"));
    }
}
