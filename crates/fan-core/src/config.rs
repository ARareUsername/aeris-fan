use crate::types::{Config, CurvePoint, FanCurve, FanMode, GameDetectionConfig, Profile, UiConfig};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

fn curve(pts: &[(u8, u8)]) -> FanCurve {
    FanCurve {
        points: pts
            .iter()
            .map(|&(temp_c, speed_pct)| CurvePoint { temp_c, speed_pct })
            .collect(),
    }
}

impl Default for Config {
    fn default() -> Self {
        let quiet_curve = curve(&[(40, 25), (55, 35), (70, 55), (80, 75), (88, 95)]);
        // Proactive cooling defaults for Acer Aspire A715-42G (unpadded RTX 3050 Ti VRMs).
        let gaming_cpu = curve(&[(45, 40), (60, 58), (70, 75), (78, 90), (84, 100)]);
        let gaming_gpu = curve(&[(45, 42), (58, 62), (68, 80), (75, 95), (80, 100)]);

        let mut profiles = BTreeMap::new();
        profiles.insert(
            "auto".into(),
            Profile {
                mode: FanMode::Auto,
                linked: false,
                manual_cpu_pct: None,
                manual_gpu_pct: None,
                cpu_curve: None,
                gpu_curve: None,
            },
        );
        profiles.insert(
            "quiet".into(),
            Profile {
                mode: FanMode::Custom,
                linked: false,
                manual_cpu_pct: None,
                manual_gpu_pct: None,
                cpu_curve: Some(quiet_curve.clone()),
                gpu_curve: Some(quiet_curve),
            },
        );
        profiles.insert(
            "gaming".into(),
            Profile {
                mode: FanMode::Custom,
                linked: false,
                manual_cpu_pct: None,
                manual_gpu_pct: None,
                cpu_curve: Some(gaming_cpu),
                gpu_curve: Some(gaming_gpu),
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

        Self {
            ac_profile: "auto".into(),
            battery_profile: "quiet".into(),
            auto_clear_manual_on_game_exit: true,
            hysteresis_c: 2,
            max_ramp_step_pct: 6,
            poll_interval_ms: 1000,
            ui: UiConfig::default(),
            game_detection: GameDetectionConfig::default(),
            profiles,
        }
    }
}

pub fn load_or_default(path: &Path) -> Result<Config, String> {
    if !path.exists() {
        let cfg = Config::default();
        // Best-effort persist default config; caller may be running read-only.
        let _ = save_atomic(path, &cfg);
        return Ok(cfg);
    }
    let text = fs::read_to_string(path)
        .map_err(|e| format!("failed to read config {}: {e}", path.display()))?;
    toml::from_str(&text)
        .map_err(|e| format!("failed to parse config {}: {e}", path.display()))
}

pub fn save_atomic(path: &Path, cfg: &Config) -> Result<(), String> {
    let text = toml::to_string_pretty(cfg)
        .map_err(|e| format!("failed to serialize config: {e}"))?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create dir {}: {e}", parent.display()))?;
        }
    }
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, text.as_bytes())
        .map_err(|e| format!("failed to write temp config {}: {e}", tmp.display()))?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("failed to replace config {}: {e}", path.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_round_trips_toml() {
        let cfg = Config::default();
        let text = toml::to_string_pretty(&cfg).unwrap();
        let parsed: Config = toml::from_str(&text).unwrap();
        assert_eq!(parsed, cfg);
        assert!(parsed.profiles.contains_key("auto"));
        assert!(parsed.profiles.contains_key("quiet"));
        assert!(parsed.profiles.contains_key("gaming"));
        assert!(parsed.profiles.contains_key("max"));
    }

    #[test]
    fn atomic_save_and_load_or_default() {
        let dir = std::env::temp_dir().join(format!("aeris-fan-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("config.toml");

        // Missing file creates and returns default.
        let cfg = load_or_default(&path).unwrap();
        assert!(path.exists());
        assert_eq!(cfg, Config::default());

        // Overwrite with modified config.
        let mut modified = cfg.clone();
        modified.hysteresis_c = 4;
        save_atomic(&path, &modified).unwrap();
        assert_eq!(load_or_default(&path).unwrap(), modified);

        // Invalid TOML returns error.
        fs::write(&path, "not valid = [toml").unwrap();
        assert!(load_or_default(&path).is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
