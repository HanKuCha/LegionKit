use crate::hardware::wmi_client::{cap_id, FanTableRow, WmiClient};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const MIN_FAN_CURVE: [u16; 10] = [1, 1, 1, 1, 1, 1, 1, 1, 3, 5];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepperParam {
    pub cap_id: u32,
    pub key: String,
    pub label: String,
    pub unit: String,
    pub is_gpu: bool,
    pub value: i32,
    pub default_value: i32,
    pub min: i32,
    pub max: i32,
    pub step: i32,
    pub discrete_steps: Vec<i32>,
}

impl StepperParam {
    pub fn clamp_snap(&self, raw: i32) -> i32 {
        if !self.discrete_steps.is_empty() {
            return *self
                .discrete_steps
                .iter()
                .min_by_key(|&&s| (s - raw).abs())
                .unwrap_or(&self.default_value);
        }
        let step = self.step.max(1);
        let clamped = raw.clamp(self.min, self.max);
        let snapped = self.min + ((clamped - self.min + step / 2) / step) * step;
        snapped.clamp(self.min, self.max)
    }

    pub fn normalized(&self) -> f32 {
        if !self.discrete_steps.is_empty() {
            let max_i = (self.discrete_steps.len().saturating_sub(1)).max(1) as f32;
            let pos = self
                .discrete_steps
                .iter()
                .position(|&v| v == self.value)
                .unwrap_or(0) as f32;
            return (pos / max_i).clamp(0.0, 1.0);
        }
        let span = (self.max - self.min).max(1) as f32;
        ((self.value - self.min) as f32 / span).clamp(0.0, 1.0)
    }

    pub fn from_normalized(&self, t: f32) -> i32 {
        let t = t.clamp(0.0, 1.0);
        if !self.discrete_steps.is_empty() {
            let max_i = self.discrete_steps.len().saturating_sub(1);
            let idx = (t * max_i as f32).round() as usize;
            return self.discrete_steps[idx.min(max_i)];
        }
        let raw = self.min as f32 + t * (self.max - self.min) as f32;
        self.clamp_snap(raw.round() as i32)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FanCurveSpec {
    pub speeds_rpm: [u16; 10],
    pub cpu_temps: [u16; 10],
    pub gpu_temps: [u16; 10],
    pub max_rpm: u32,
}

impl Default for FanCurveSpec {
    fn default() -> Self {
        Self {
            speeds_rpm: [0, 1600, 1800, 2200, 2400, 3000, 3300, 3600, 4500, 5600],
            cpu_temps: [0, 42, 46, 50, 55, 60, 65, 70, 75, 80],
            gpu_temps: [0, 42, 46, 50, 55, 60, 65, 70, 75, 80],
            max_rpm: 5600,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GodModePreset {
    pub name: String,
    pub values: HashMap<String, i32>,
    pub fan_table: [u16; 10],
    pub fan_full_speed: bool,
}

impl Default for GodModePreset {
    fn default() -> Self {
        Self {
            name: "默认配置".into(),
            values: HashMap::new(),
            fan_table: [1, 2, 3, 3, 3, 3, 3, 3, 3, 5],
            fan_full_speed: false,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct GodModeCapabilities {
    pub supported: bool,
    pub params: Vec<StepperParam>,
    pub fan_spec: FanCurveSpec,
}

const KNOWN_GODMODE_CAPS: &[(u32, &str, &str, &str, bool)] = &[
    (cap_id::CPU_LONG_TERM_POWER_LIMIT, "CPULongTermPowerLimit", "CPU 长时功耗限制 (PL1)", "W", false),
    (cap_id::CPU_SHORT_TERM_POWER_LIMIT, "CPUShortTermPowerLimit", "CPU 短时功耗限制 (PL2)", "W", false),
    (cap_id::CPU_PEAK_POWER_LIMIT, "CPUPeakPowerLimit", "CPU 峰值功耗限制", "W", false),
    (cap_id::CPU_CROSS_LOADING_POWER_LIMIT, "CPUCrossLoadingPowerLimit", "CPU 双烤功耗限制 (Cross-Load)", "W", false),
    (cap_id::CPU_PL1_TAU, "CPUPL1Tau", "CPU PL1 睿频时间窗口 (Tau)", "s", false),
    (cap_id::APU_SPPT_POWER_LIMIT, "APUsPPTPowerLimit", "APU sPPT 功耗限制", "W", false),
    (cap_id::CPU_TEMP_LIMIT, "CPUTemperatureLimit", "CPU 温度墙", "°C", false),
    (cap_id::GPU_CONFIGURABLE_TGP, "GPUConfigurableTGP", "GPU 基础功耗上限 (cTGP)", "W", true),
    (cap_id::GPU_POWER_BOOST, "GPUPowerBoost", "GPU 动态加速功耗 (Dynamic Boost)", "W", true),
    (cap_id::GPU_TEMP_LIMIT, "GPUTemperatureLimit", "GPU 温度墙", "°C", true),
    (cap_id::GPU_TOTAL_POWER_OFFSET, "GPUTotalProcessingPowerTargetOnAcOffsetFromBaseline", "GPU 总功耗目标偏移", "W", true),
    (cap_id::GPU_TO_CPU_DYNAMIC_BOOST, "GPUToCPUDynamicBoost", "GPU 至 CPU 动态功耗分配", "W", true),
];

pub fn discover_godmode(wmi: &WmiClient) -> GodModeCapabilities {
    let mut caps = GodModeCapabilities::default();
    if !wmi.has_class("LENOVO_OTHER_METHOD") {
        return caps;
    }

    let range_list = wmi.read_capability_data_01();
    let discrete_map = wmi.read_discrete_data();

    for &(cid, key, label, unit, is_gpu) in KNOWN_GODMODE_CAPS {
        let Some(rc) = range_list.iter().find(|r| r.id == cid) else {
            continue;
        };
        let mut steps = discrete_map.get(&cid).cloned().unwrap_or_default();
        steps.sort_unstable();
        steps.dedup();
        if rc.step == 0 && steps.is_empty() {
            continue;
        }
        let current = wmi.get_godmode_value(cid).unwrap_or(rc.default_value);
        let min = if !steps.is_empty() {
            *steps.first().unwrap_or(&rc.min)
        } else {
            rc.min
        };
        let max = if !steps.is_empty() {
            *steps.last().unwrap_or(&rc.max)
        } else {
            rc.max
        };
        let mut param = StepperParam {
            cap_id: cid,
            key: key.into(),
            label: label.into(),
            unit: unit.into(),
            is_gpu,
            value: current,
            default_value: rc.default_value,
            min,
            max,
            step: rc.step,
            discrete_steps: steps,
        };
        param.value = param.clamp_snap(param.value);
        caps.params.push(param);
    }

    let fan_rows = wmi.read_fan_table_data();
    caps.fan_spec = extract_fan_spec(&fan_rows);
    caps.supported = !caps.params.is_empty();
    caps
}

fn extract_fan_spec(rows: &[FanTableRow]) -> FanCurveSpec {
    let mut spec = FanCurveSpec::default();
    // Mode 255 = Custom/GodMode (fallback to any row with 10 points)
    let pick = |fan_id: u8, sensor_id: u8| -> Option<&FanTableRow> {
        rows.iter()
            .find(|r| r.fan_id == fan_id && r.sensor_id == sensor_id && r.mode == 255 && r.fan_speeds.len() == 10)
            .or_else(|| {
                rows.iter().find(|r| {
                    r.fan_id == fan_id && r.sensor_id == sensor_id && r.fan_speeds.len() == 10
                })
            })
    };

    if let Some(cpu_row) = pick(1, 4) {
        spec.max_rpm = cpu_row.max_speed.max(4500);
        for i in 0..10 {
            spec.speeds_rpm[i] = cpu_row.fan_speeds[i];
            if cpu_row.sensor_temps.len() == 10 {
                spec.cpu_temps[i] = cpu_row.sensor_temps[i];
            }
        }
    }
    if let Some(gpu_row) = pick(2, 5) {
        spec.max_rpm = spec.max_rpm.max(gpu_row.max_speed);
        if gpu_row.sensor_temps.len() == 10 {
            for i in 0..10 {
                spec.gpu_temps[i] = gpu_row.sensor_temps[i];
            }
        }
    }
    spec
}

pub fn sanitize_fan_table(raw: [u16; 10]) -> [u16; 10] {
    let mut out = raw;
    for i in 0..10 {
        out[i] = out[i].clamp(MIN_FAN_CURVE[i], 10);
        if i > 0 && out[i] < out[i - 1] {
            out[i] = out[i - 1];
        }
    }
    out
}

pub fn build_fan_table_bytes(points: [u16; 10]) -> [u8; 64] {
    let safe = sanitize_fan_table(points);
    let mut buf = [0u8; 64];
    buf[0] = 1; // FSTM = 1
    buf[1] = 0; // FSID = 0
    // buf[2..6] = FSTL = 0u32 LE
    for (i, &v) in safe.iter().enumerate() {
        let off = 6 + i * 2;
        let le = v.to_le_bytes();
        buf[off] = le[0];
        buf[off + 1] = le[1];
    }
    buf
}

pub fn apply_godmode_preset(
    wmi: &WmiClient,
    caps: &GodModeCapabilities,
    preset: &GodModePreset,
) -> Result<(), String> {
    for param in &caps.params {
        let desired = preset
            .values
            .get(&param.key)
            .copied()
            .unwrap_or(param.default_value);
        let safe_val = param.clamp_snap(desired);
        let res = wmi.set_godmode_value(param.cap_id, safe_val);
        if let Err(e) = res {
            // GPU capabilities may fail gracefully when dGPU is powered off / iGPU-only mode
            if !param.is_gpu {
                return Err(format!("应用 {} 失败: {e}", param.label));
            }
        }
    }

    if preset.fan_full_speed {
        wmi.set_feature_value(cap_id::FAN_FULL_SPEED, 1)?;
    } else {
        wmi.set_feature_value(cap_id::FAN_FULL_SPEED, 0)?;
        let bytes = build_fan_table_bytes(preset.fan_table);
        wmi.fan_set_table(&bytes)?;
    }
    Ok(())
}
