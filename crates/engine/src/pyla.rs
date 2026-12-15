//! One-way import. Never deserialize an entire foreign profile into Settings.
use crate::{files, settings::Settings};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::path::Path;

fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| n.is_finite())
}

/// Import portable fields only. Ignore unknown files and never follow style paths.
pub fn import(folder: &Path) -> Result<Settings> {
    let mut profile = json!({});
    let mut found = false;
    for name in [
        "general_config",
        "bot_config",
        "debug_settings",
        "time_thresholds",
        "buttons_config",
    ] {
        let path = folder.join(format!("{name}.toml"));
        if !path.try_exists()? {
            continue;
        }
        let bytes = files::read_limited(&path, 1 << 20)?;
        let raw = std::str::from_utf8(&bytes)?.trim_start_matches('\u{feff}');
        let table: toml::Table =
            toml::from_str(raw).map_err(|_| anyhow::anyhow!("Invalid TOML in {name}.toml"))?;
        for (key, val) in table {
            let v = serde_json::to_value(val)?;
            let invalid = || anyhow::anyhow!("Invalid {key} in {name}.toml");
            let numeric = || number(&v).ok_or_else(invalid);
            let integer = |scale: f64| -> Result<Value> {
                let n = numeric()? * scale;
                ensure!(
                    n >= 0. && n <= u32::MAX as f64 && n.fract() == 0.,
                    "Invalid {key} in {name}.toml"
                );
                Ok(json!(n as u32))
            };
            let (target, value) = match (name, key.as_str()) {
                ("general_config", "used_threads" | "max_fps") if v == "auto" => continue,
                ("general_config", "used_threads") => ("threads", integer(1.)?),
                ("general_config", "max_fps") => ("combat_fps", integer(1.)?),
                ("general_config", "run_for_minutes") => ("minutes", json!(numeric()?)),
                ("general_config", "brawl_stars_package") => ("package", v),
                ("bot_config", "entity_detection_confidence") => ("confidence", json!(numeric()?)),
                ("bot_config", "gamemode_elements_confidence") => {
                    ("objective_confidence", json!(numeric()?))
                }
                ("bot_config", "read_badges") => {
                    ("read_badges", json!(v.as_bool().ok_or_else(invalid)?))
                }
                ("bot_config", "minimum_attack_delay") => {
                    ("minimum_attack_delay", json!(numeric()?))
                }
                ("bot_config", "projectile_detection_model") if v == "off" => {
                    ("projectile_dodge", json!(false))
                }
                ("bot_config", "play_again_on_win") => (
                    "play_again_on_win",
                    match v.as_str() {
                        Some("yes") => json!(true),
                        Some("no") => json!(false),
                        _ => json!(v.as_bool().ok_or_else(invalid)?),
                    },
                ),
                ("debug_settings", "capture_bitrate_mbps") => {
                    ("capture_bitrate", integer(1_000_000.)?)
                }
                ("debug_settings", "press_showdown_exit") => ("press_showdown_exit", v),
                ("debug_settings", "cpu_or_gpu")
                    if matches!(v.as_str(), Some("auto" | "cpu" | "coreml")) =>
                {
                    ("provider", v)
                }
                ("time_thresholds", "frozen_screen_restart" | "no_detections_restart") => {
                    (key.as_str(), integer(1.)?)
                }
                ("buttons_config", button) => {
                    let control = match button {
                        "movement_joystick" => "move",
                        "attack_joystick" => "attack",
                        "super_joystick" => "super",
                        "gadget_joystick" => "gadget",
                        "hypercharge" => "hypercharge",
                        _ => continue,
                    };
                    let [x, y]: [f64; 2] = serde_json::from_value(v).map_err(|_| invalid())?;
                    profile["controls"][control] = json!([x / 1920., y / 1080.]);
                    found = true;
                    continue;
                }
                _ => continue,
            };
            profile[target] = value;
            found = true;
        }
    }
    ensure!(found, "No supported Pyla settings found");
    Settings::from_value(profile).context("Invalid imported settings")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn imports_only_portable_values() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::write(
            root.join("general_config.toml"),
            "\u{feff}used_threads='auto'\nmax_fps='30'\nplayer_tag='private'",
        )?;
        fs::write(
            root.join("bot_config.toml"),
            "entity_detection_confidence=0.7\ngamemode_elements_confidence=0.5\nplay_again_on_win='yes'\ncurrent_playstyle='private'\nread_badges=false\nprojectile_detection_model='off'\nminimum_attack_delay=0.5",
        )?;
        fs::write(root.join("debug_settings.toml"), "capture_bitrate_mbps=8.0")?;
        fs::write(
            root.join("buttons_config.toml"),
            "movement_joystick=[192,540]",
        )?;
        fs::write(
            root.join("time_thresholds.toml"),
            "no_detections_restart=42.0",
        )?;
        fs::write(root.join("webhook_config.toml"), "invalid TOML")?;
        let s = import(root)?;
        assert_eq!(s.controls["move"], [0.1, 0.5]);
        assert_eq!(s.capture_bitrate, 8_000_000);
        assert_eq!(s.combat_fps, 30);
        assert_eq!(s.no_detections_restart, 42);
        assert_eq!(s.objective_confidence, Some(0.5));
        assert!(s.play_again_on_win);
        assert!(!s.projectile_dodge && !s.read_badges);
        assert_eq!(s.minimum_attack_delay, 0.5);
        let raw = s.save(None)?;
        assert!(!raw.contains("private"));
        assert_eq!(s, Settings::parse(&raw)?);
        Ok(())
    }

    #[test]
    fn rejects_empty_or_invalid_imports() -> Result<()> {
        let dir = tempfile::tempdir()?;
        assert!(import(dir.path()).is_err());
        for bad in [
            "gamemode_elements_confidence=1.1",
            "entity_detection_confidence=nan",
            "play_again_on_win='maybe'",
        ] {
            fs::write(dir.path().join("bot_config.toml"), bad)?;
            assert!(import(dir.path()).is_err());
        }
        Ok(())
    }
}
