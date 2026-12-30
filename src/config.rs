use crate::hardware::godmode::GodModePreset;
use crate::hardware::PowerMode;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemePreference {
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TextRenderMode {
    #[default]
    ClearType,
    Grayscale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FontPreference {
    #[default]
    SystemDefault,
    NotoSans,
}

#[allow(dead_code)]
impl ThemePreference {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "跟随系统",
            Self::Dark => "深色",
            Self::Light => "浅色",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PowerRule {
    pub enabled: bool,
    pub power_mode: Option<PowerMode>,
    pub refresh_rate_hz: Option<u32>,
    pub overdrive: Option<bool>,
}

impl Default for PowerRule {
    fn default() -> Self {
        Self {
            enabled: false,
            power_mode: None,
            refresh_rate_hz: None,
            overdrive: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutomationConfig {
    pub enabled: bool,
    pub on_ac_connected: PowerRule,
    pub on_ac_disconnected: PowerRule,
}

impl Default for AutomationConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            on_ac_connected: PowerRule {
                enabled: true,
                power_mode: Some(PowerMode::Performance),
                refresh_rate_hz: None,
                overdrive: None,
            },
            on_ac_disconnected: PowerRule {
                enabled: true,
                power_mode: Some(PowerMode::Quiet),
                refresh_rate_hz: None,
                overdrive: None,
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub theme: ThemePreference,
    #[serde(default)]
    pub text_render_mode: TextRenderMode,
    #[serde(default)]
    pub font_preference: FontPreference,
    pub minimize_to_tray: bool,
    pub minimize_on_close: bool,
    pub show_osd: bool,
    pub sensor_poll_ms: u64,
    pub window_width: i32,
    pub window_height: i32,
    pub power_plan_mapping_enabled: bool,
    pub power_plans: HashMap<PowerMode, String>,
    pub active_preset_idx: usize,
    pub presets: Vec<GodModePreset>,
    pub automation: AutomationConfig,
    pub imported_from_llt: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            text_render_mode: TextRenderMode::ClearType,
            font_preference: FontPreference::SystemDefault,
            minimize_to_tray: true,
            minimize_on_close: true,
            show_osd: true,
            sensor_poll_ms: 1500,
            window_width: 1040,
            window_height: 760,
            power_plan_mapping_enabled: false,
            power_plans: HashMap::new(),
            active_preset_idx: 0,
            presets: vec![GodModePreset::default()],
            automation: AutomationConfig::default(),
            imported_from_llt: false,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("LegionKit").join("config.json")
    }

    pub fn load_or_init() -> Self {
        let path = Self::config_path();
        if let Ok(text) = fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<Self>(&text) {
                if cfg.presets.is_empty() {
                    cfg.presets.push(GodModePreset::default());
                }
                if cfg.active_preset_idx >= cfg.presets.len() {
                    cfg.active_preset_idx = 0;
                }
                return cfg;
            }
        }

        let mut cfg = Self::default();
        if cfg.import_from_legacy_llt() {
            cfg.imported_from_llt = true;
        }
        cfg.save();
        cfg
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let tmp = path.with_extension("json.tmp");
            if fs::write(&tmp, &json).is_ok() {
                let _ = fs::rename(&tmp, &path);
            } else {
                let _ = fs::write(&path, &json);
            }
        }
    }

    pub fn active_preset(&self) -> &GodModePreset {
        self.presets
            .get(self.active_preset_idx)
            .unwrap_or(&self.presets[0])
    }

    pub fn active_preset_mut(&mut self) -> &mut GodModePreset {
        if self.presets.is_empty() {
            self.presets.push(GodModePreset::default());
        }
        if self.active_preset_idx >= self.presets.len() {
            self.active_preset_idx = 0;
        }
        &mut self.presets[self.active_preset_idx]
    }

    pub fn mapped_power_plan(&self, mode: PowerMode) -> Option<String> {
        if !self.power_plan_mapping_enabled {
            return None;
        }
        self.power_plans.get(&mode).cloned()
    }

    /// Read-only migration from legacy `%LOCALAPPDATA%\LenovoLegionToolkit\` JSON files.
    pub fn import_from_legacy_llt(&mut self) -> bool {
        let Some(local_app) = std::env::var_os("LOCALAPPDATA") else {
            return false;
        };
        let llt_dir = PathBuf::from(local_app).join("LenovoLegionToolkit");
        if !llt_dir.is_dir() {
            return false;
        }

        let mut imported_any = false;

        // 1. Import settings.json
        if let Ok(raw) = fs::read_to_string(llt_dir.join("settings.json")) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(b) = v.get("MinimizeToTray").and_then(|x| x.as_bool()) {
                    self.minimize_to_tray = b;
                }
                if let Some(b) = v.get("MinimizeOnClose").and_then(|x| x.as_bool()) {
                    self.minimize_on_close = b;
                }
                if let Some(b) = v.get("DontShowNotifications").and_then(|x| x.as_bool()) {
                    self.show_osd = !b;
                }
                if let Some(theme) = v.get("Theme").and_then(|x| x.as_str()) {
                    self.theme = match theme {
                        "Dark" => ThemePreference::Dark,
                        "Light" => ThemePreference::Light,
                        _ => ThemePreference::System,
                    };
                }
                imported_any = true;
            }
        }

        // 2. Import godmode.json
        if let Ok(raw) = fs::read_to_string(llt_dir.join("godmode.json")) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                let active_id = v.get("ActivePresetId").and_then(|x| x.as_str());
                if let Some(presets_obj) = v.get("Presets").and_then(|x| x.as_object()) {
                    let mut migrated = Vec::new();
                    let mut active_idx = 0usize;
                    for (id, p) in presets_obj {
                        if Some(id.as_str()) == active_id {
                            active_idx = migrated.len();
                        }
                        let name = p
                            .get("Name")
                            .and_then(|x| x.as_str())
                            .unwrap_or("默认配置")
                            .to_string();
                        let mut values = HashMap::new();
                        for key in [
                            "CPULongTermPowerLimit",
                            "CPUShortTermPowerLimit",
                            "CPUPeakPowerLimit",
                            "CPUCrossLoadingPowerLimit",
                            "CPUPL1Tau",
                            "APUsPPTPowerLimit",
                            "CPUTemperatureLimit",
                            "GPUPowerBoost",
                            "GPUConfigurableTGP",
                            "GPUTemperatureLimit",
                            "GPUTotalProcessingPowerTargetOnAcOffsetFromBaseline",
                            "GPUToCPUDynamicBoost",
                        ] {
                            if let Some(val) =
                                p.get(key).and_then(|o| o.get("Value")).and_then(|x| x.as_i64())
                            {
                                values.insert(key.to_string(), val as i32);
                            }
                        }

                        let mut fan_table = [1u16, 2, 3, 3, 3, 3, 3, 3, 3, 5];
                        if let Some(ft) = p.get("FanTable") {
                            for i in 0..10 {
                                let k = format!("FSS{i}");
                                if let Some(fv) = ft.get(&k).and_then(|x| x.as_u64()) {
                                    fan_table[i] = fv as u16;
                                }
                            }
                        }
                        let fan_full_speed = p
                            .get("FanFullSpeed")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(false);

                        migrated.push(GodModePreset {
                            name: if name == "Default" {
                                "从 LLT 导入的默认配置".into()
                            } else {
                                name
                            },
                            values,
                            fan_table,
                            fan_full_speed,
                        });
                    }
                    if !migrated.is_empty() {
                        self.presets = migrated;
                        self.active_preset_idx = active_idx;
                        imported_any = true;
                    }
                }
            }
        }

        // 3. Import automation.json
        if let Ok(raw) = fs::read_to_string(llt_dir.join("automation.json")) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(en) = v.get("IsEnabled").and_then(|x| x.as_bool()) {
                    self.automation.enabled = en;
                }
                if let Some(pipes) = v.get("Pipelines").and_then(|x| x.as_array()) {
                    for pipe in pipes {
                        let Some(trig_type) = pipe
                            .get("Trigger")
                            .and_then(|t| t.get("$type"))
                            .and_then(|s| s.as_str())
                        else {
                            continue;
                        };
                        let rule = if trig_type.contains("ACAdapterConnected") {
                            &mut self.automation.on_ac_connected
                        } else if trig_type.contains("ACAdapterDisconnected") {
                            &mut self.automation.on_ac_disconnected
                        } else {
                            continue;
                        };
                        if let Some(steps) = pipe.get("Steps").and_then(|s| s.as_array()) {
                            for step in steps {
                                let stype =
                                    step.get("$type").and_then(|s| s.as_str()).unwrap_or("");
                                if stype.contains("PowerModeAutomationStep") {
                                    if let Some(pm) = step.get("State").and_then(|s| s.as_str()) {
                                        rule.enabled = true;
                                        rule.power_mode = match pm {
                                            "Quiet" => Some(PowerMode::Quiet),
                                            "Balance" => Some(PowerMode::Balance),
                                            "Performance" => Some(PowerMode::Performance),
                                            "GodMode" => Some(PowerMode::Custom),
                                            _ => None,
                                        };
                                    }
                                } else if stype.contains("RefreshRateAutomationStep") {
                                    if let Some(hz) = step
                                        .get("State")
                                        .and_then(|s| s.get("Frequency"))
                                        .and_then(|f| f.as_u64())
                                    {
                                        rule.enabled = true;
                                        rule.refresh_rate_hz = Some(hz as u32);
                                    }
                                } else if stype.contains("OverDriveAutomationStep") {
                                    if let Some(od) = step.get("State").and_then(|s| s.as_str()) {
                                        rule.enabled = true;
                                        rule.overdrive = Some(od == "On");
                                    }
                                }
                            }
                        }
                    }
                    imported_any = true;
                }
            }
        }

        imported_any
    }
}
