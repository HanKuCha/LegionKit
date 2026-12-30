use crate::config::{AppConfig, PowerRule};
use crate::hardware::battery::is_ac_online;
use crate::hardware::{HardwareHandle, HwCommand};

/// Zero-polling event-driven automation controller.
/// Driven directly by Win32 `WM_POWERBROADCAST` (`PBT_APMPOWERSTATUSCHANGE`).
pub struct AutomationEngine {
    last_ac_online: bool,
}

impl AutomationEngine {
    pub fn new() -> Self {
        Self {
            last_ac_online: is_ac_online(),
        }
    }

    /// Called when Windows broadcasts `PBT_APMPOWERSTATUSCHANGE`.
    /// Deduplicates battery-percentage updates so rules fire ONLY on real AC transitions.
    pub fn on_power_status_broadcast(&mut self, cfg: &AppConfig, hw: &HardwareHandle) -> Option<String> {
        let now_online = is_ac_online();
        if now_online == self.last_ac_online {
            return None;
        }
        self.last_ac_online = now_online;

        if !cfg.automation.enabled {
            return None;
        }

        let (label, rule) = if now_online {
            ("已接通电源", &cfg.automation.on_ac_connected)
        } else {
            ("已切换至电池", &cfg.automation.on_ac_disconnected)
        };

        if !rule.enabled {
            return None;
        }

        apply_rule(rule, cfg, hw);
        Some(format!("自动化：{label}"))
    }
}

pub fn apply_rule(rule: &PowerRule, cfg: &AppConfig, hw: &HardwareHandle) {
    if let Some(pm) = rule.power_mode {
        hw.send(HwCommand::SetPowerMode(pm, cfg.mapped_power_plan(pm)));
    }
    if let Some(hz) = rule.refresh_rate_hz {
        hw.send(HwCommand::SetRefreshRate(hz));
    }
    if let Some(od) = rule.overdrive {
        hw.send(HwCommand::SetOverDrive(od));
    }
}
