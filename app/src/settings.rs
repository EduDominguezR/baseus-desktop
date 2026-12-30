use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::theme::Style;

/// Default strength byte understood by the Baseus firmware.
pub const DEFAULT_ANC_LEVEL: u8 = 0x68;

pub const CURRENT_VERSION: u32 = 2;
/// Driver id under which pre-multi-device settings are kept.
pub const LEGACY_DRIVER_KEY: &str = "baseus";

fn current_version() -> u32 {
    CURRENT_VERSION
}

/// Sound preferences for one device, stored as raw wire values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceSettings {
    pub anc_mode: u8,
    pub anc_level: u8,
    pub eq_preset: u8,
    pub game_mode: bool,
}

impl Default for DeviceSettings {
    fn default() -> Self {
        Self {
            anc_mode: 0,
            anc_level: DEFAULT_ANC_LEVEL,
            eq_preset: 0,
            game_mode: false,
        }
    }
}

/// Preferences that survive a restart.
///
/// "Start with Windows" is not stored here on purpose: the registry is the
/// truth, so the app and the Task Manager cannot disagree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(default = "current_version")]
    pub version: u32,
    pub minimize_to_tray: bool,
    pub low_battery_alerts: bool,
    pub connection_alerts: bool,
    #[serde(default)]
    pub style: Style,
    /// Per-device preferences keyed by `DeviceInfo::key()`.
    pub devices: BTreeMap<String, DeviceSettings>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            minimize_to_tray: true,
            low_battery_alerts: true,
            connection_alerts: true,
            style: Style::HiFi,
            devices: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// Looks up the connected device first, then the driver-wide fallback.
    pub fn device(&self, device_key: Option<&str>, driver_id: &str) -> DeviceSettings {
        device_key
            .and_then(|key| self.devices.get(key))
            .or_else(|| self.devices.get(driver_id))
            .cloned()
            .unwrap_or_default()
    }

    /// Returns the entry to update for the active device, seeding it from the
    /// fallback so changing one field does not reset the others.
    pub fn device_mut(&mut self, device_key: Option<&str>, driver_id: &str) -> &mut DeviceSettings {
        let key = device_key.unwrap_or(driver_id).to_owned();
        if !self.devices.contains_key(&key) {
            let fallback = self.device(device_key, driver_id);
            self.devices.insert(key.clone(), fallback);
        }
        self.devices.get_mut(&key).expect("inserted above")
    }
}

/// Flat layout written by versions before per-device settings.
#[derive(Debug, Deserialize)]
#[serde(default)]
struct LegacySettings {
    minimize_to_tray: bool,
    low_battery_alerts: bool,
    style: Style,
    anc_mode: u8,
    anc_level: u8,
    eq_preset: u8,
    game_mode: bool,
}

impl Default for LegacySettings {
    fn default() -> Self {
        let defaults = Settings::default();
        let device = DeviceSettings::default();
        Self {
            minimize_to_tray: defaults.minimize_to_tray,
            low_battery_alerts: defaults.low_battery_alerts,
            style: defaults.style,
            anc_mode: device.anc_mode,
            anc_level: device.anc_level,
            eq_preset: device.eq_preset,
            game_mode: device.game_mode,
        }
    }
}

fn path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|base| {
        PathBuf::from(base)
            .join("AudifonosBaseus")
            .join("settings.json")
    })
}

pub fn load() -> Settings {
    match path() {
        Some(file) => load_from(&file),
        None => Settings::default(),
    }
}

fn load_from(file: &Path) -> Settings {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Settings::default();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Settings::default();
    };
    let new_format = value.get("version").is_some() || value.get("devices").is_some();
    if new_format {
        return serde_json::from_value(value).unwrap_or_default();
    }
    let Ok(legacy) = serde_json::from_value::<LegacySettings>(value) else {
        return Settings::default();
    };
    let mut devices = BTreeMap::new();
    devices.insert(
        LEGACY_DRIVER_KEY.to_owned(),
        DeviceSettings {
            anc_mode: legacy.anc_mode,
            anc_level: legacy.anc_level,
            eq_preset: legacy.eq_preset,
            game_mode: legacy.game_mode,
        },
    );
    let migrated = Settings {
        version: CURRENT_VERSION,
        minimize_to_tray: legacy.minimize_to_tray,
        low_battery_alerts: legacy.low_battery_alerts,
        connection_alerts: true,
        style: legacy.style,
        devices,
    };
    persist_migration(file, &migrated);
    migrated
}

/// Writes the new format next to the original and only replaces it once the
/// written file parses back to the same settings. On any failure the original
/// stays as it was.
fn persist_migration(file: &Path, settings: &Settings) {
    let Ok(text) = serde_json::to_string_pretty(settings) else {
        return;
    };
    let tmp = file.with_extension("json.tmp");
    if std::fs::write(&tmp, &text).is_err() {
        return;
    }
    let verified = std::fs::read_to_string(&tmp)
        .ok()
        .and_then(|read| serde_json::from_str::<Settings>(&read).ok())
        .is_some_and(|parsed| parsed == *settings);
    if !verified {
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    if std::fs::rename(&tmp, file).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

pub fn save(settings: &Settings) -> std::io::Result<()> {
    let Some(file) = path() else {
        return Ok(());
    };
    save_to(&file, settings)
}

fn save_to(file: &Path, settings: &Settings) -> std::io::Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?;
    std::fs::write(file, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "audifonos-settings-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir.join("settings.json")
    }

    #[test]
    fn connection_alerts_default_on_and_disabled_value_survives() {
        let old: Settings = serde_json::from_str(r#"{"version":2,"devices":{}}"#).unwrap();
        assert!(old.connection_alerts);
        let disabled = Settings {
            connection_alerts: false,
            ..old
        };
        let text = serde_json::to_string(&disabled).unwrap();
        let restored: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(restored, disabled);
        assert_eq!(serde_json::to_string(&restored).unwrap(), text);
    }

    #[test]
    fn old_settings_without_style_load_as_hifi() {
        let old = r#"{"minimize_to_tray":false,"low_battery_alerts":true}"#;
        let legacy: LegacySettings = serde_json::from_str(old).expect("legacy settings");
        assert_eq!(legacy.style, Style::HiFi);
        assert!(!legacy.minimize_to_tray);
        assert_eq!(legacy.anc_mode, 0);
        assert_eq!(legacy.anc_level, DEFAULT_ANC_LEVEL);
        assert_eq!(legacy.eq_preset, 0);
        assert!(!legacy.game_mode);
    }

    #[test]
    fn device_preferences_round_trip() {
        let settings = Settings {
            style: Style::Sonoma,
            minimize_to_tray: false,
            low_battery_alerts: false,
            ..Settings::default()
        };
        let mut settings = settings;
        settings.devices.insert(
            "aabbccddeeff".to_owned(),
            DeviceSettings {
                anc_mode: 2,
                anc_level: 0x80,
                eq_preset: 3,
                game_mode: true,
            },
        );
        let json = serde_json::to_string(&settings).expect("serialize");
        let back: Settings = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, settings);
        assert_eq!(back.version, CURRENT_VERSION);
    }

    #[test]
    fn style_round_trips() {
        for style in [Style::HiFi, Style::Sonoma] {
            let settings = Settings {
                style,
                ..Settings::default()
            };
            let json = serde_json::to_string(&settings).expect("serialize");
            let back: Settings = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(back.style, style);
        }
    }

    #[test]
    fn legacy_file_migrates_to_baseus_fallback_idempotently() {
        let file = temp_file("migrate");
        let legacy = r#"{
            "minimize_to_tray": false,
            "low_battery_alerts": true,
            "anc_mode": 2,
            "anc_level": 128,
            "eq_preset": 3,
            "game_mode": true
        }"#;
        std::fs::write(&file, legacy).expect("write legacy");

        let migrated = load_from(&file);
        assert_eq!(migrated.version, CURRENT_VERSION);
        assert!(!migrated.minimize_to_tray);
        assert_eq!(migrated.style, Style::HiFi);
        let baseus = migrated
            .devices
            .get(LEGACY_DRIVER_KEY)
            .expect("baseus entry");
        assert_eq!(baseus.anc_mode, 2);
        assert_eq!(baseus.anc_level, 128);
        assert_eq!(baseus.eq_preset, 3);
        assert!(baseus.game_mode);

        let first_bytes = std::fs::read(&file).expect("migrated file");
        let parsed: serde_json::Value = serde_json::from_slice(&first_bytes).expect("json");
        assert_eq!(parsed["version"], CURRENT_VERSION);
        assert!(parsed.get("anc_mode").is_none());
        assert_eq!(parsed["devices"][LEGACY_DRIVER_KEY]["anc_level"], 128);

        let second = load_from(&file);
        assert_eq!(second, migrated);
        assert_eq!(std::fs::read(&file).expect("re-read"), first_bytes);
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn unreadable_file_is_left_untouched() {
        let file = temp_file("invalid");
        std::fs::write(&file, "not json").expect("write invalid");
        assert_eq!(load_from(&file), Settings::default());
        assert_eq!(
            std::fs::read_to_string(&file).expect("still there"),
            "not json"
        );
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn lookup_prefers_device_then_driver_fallback_then_default() {
        let mut settings = Settings::default();
        let mut fallback = DeviceSettings {
            anc_mode: 1,
            ..DeviceSettings::default()
        };
        settings
            .devices
            .insert(LEGACY_DRIVER_KEY.to_owned(), fallback.clone());
        assert_eq!(settings.device(Some("aabb"), "baseus"), fallback);
        fallback.anc_mode = 2;
        settings.devices.insert("aabb".to_owned(), fallback.clone());
        assert_eq!(settings.device(Some("aabb"), "baseus"), fallback);
        assert_eq!(
            settings.device(Some("ccdd"), "tozo").anc_mode,
            DeviceSettings::default().anc_mode
        );

        let entry = settings.device_mut(Some("ccdd"), "tozo");
        assert_eq!(entry.anc_mode, 0);
        entry.game_mode = true;
        assert!(settings.devices["ccdd"].game_mode);
    }

    #[test]
    fn save_and_load_round_trip_with_devices() {
        let file = temp_file("roundtrip");
        let mut settings = Settings {
            style: Style::Sonoma,
            ..Settings::default()
        };
        settings.devices.insert(
            "001122334455".to_owned(),
            DeviceSettings {
                anc_mode: 1,
                anc_level: 0x42,
                eq_preset: 2,
                game_mode: true,
            },
        );
        save_to(&file, &settings).expect("save");
        assert_eq!(load_from(&file), settings);
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }
}
