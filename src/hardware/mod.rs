pub mod battery;
pub mod cpu;
pub mod display;
pub mod energy_drv;
pub mod godmode;
pub mod nvapi;
pub mod power_plan;
pub mod wmi_client;

use crate::config::AppConfig;
use battery::{BatteryReader, BatterySnapshot};
use cpu::CpuSampler;
use display::DisplayInfo;
use energy_drv::{AlwaysOnUsbMode, BatteryMode, EnergyDriver, WhiteKbBacklight};
use godmode::{GodModeCapabilities, GodModePreset};
use nvapi::{GpuBackend, GpuSnapshot};
use power_plan::WindowsPowerPlan;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wmi_client::{cap_id, MachineInfo, WmiClient};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PowerMode {
    Quiet,
    Balance,
    Performance,
    Custom,
}

impl PowerMode {
    pub fn to_wmi_raw(self) -> u32 {
        match self {
            Self::Quiet => 1,
            Self::Balance => 2,
            Self::Performance => 3,
            Self::Custom => 255,
        }
    }

    pub fn from_wmi_raw(v: i32) -> Self {
        match v {
            1 => Self::Quiet,
            2 => Self::Balance,
            3 => Self::Performance,
            255 => Self::Custom,
            _ => Self::Balance,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Quiet => "安静",
            Self::Balance => "均衡",
            Self::Performance => "野兽",
            Self::Custom => "自定义",
        }
    }

    pub fn accent_rgb(self) -> (u8, u8, u8) {
        match self {
            Self::Quiet => (56, 189, 248),      // Cool Cyan-Blue
            Self::Balance => (240, 244, 248),   // Crisp White/Silver
            Self::Performance => (244, 63, 94), // Crimson Red
            Self::Custom => (168, 85, 247),     // Legion Purple
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HybridMode {
    On,         // Hybrid (GSync=0, IGPU=0)
    OnIGPUOnly, // Hybrid-iGPU Only (GSync=0, IGPU=1)
    OnAuto,     // Hybrid-Auto (GSync=0, IGPU=2)
    Off,        // dGPU Direct (GSync=1, IGPU=0)
}

impl HybridMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::On => "混合模式",
            Self::OnIGPUOnly => "纯核显模式",
            Self::OnAuto => "混合自动",
            Self::Off => "独显直连",
        }
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct SensorSample {
    pub cpu_usage: i32,
    pub cpu_temp: i32,
    pub cpu_clock_mhz: i32,
    pub cpu_max_clock_mhz: i32,
    pub cpu_fan_rpm: i32,
    pub cpu_fan_max_rpm: i32,
    pub gpu_temp: i32,
    pub gpu_fan_rpm: i32,
    pub gpu_fan_max_rpm: i32,
    pub gpu: GpuSnapshot,
}

#[derive(Debug, Clone)]
pub struct HardwareSnapshot {
    pub initialized: bool,
    pub machine: MachineInfo,
    pub supports_godmode: bool,
    pub supports_ai_mode: bool,
    pub supports_gsync: bool,
    pub supports_igpu_mode: bool,
    pub supports_overdrive: bool,
    pub supports_touchpad: bool,
    pub supports_winkey: bool,
    pub supports_flip_to_start: bool,
    pub supports_instant_boot: bool,
    pub supports_white_kb: bool,
    pub supports_energy_drv: bool,

    pub power_mode: PowerMode,
    pub ai_mode_enabled: bool,
    pub hybrid_mode: HybridMode,
    pub pending_reboot_for_gpu: bool,
    pub battery_mode: BatteryMode,
    pub always_on_usb: AlwaysOnUsbMode,
    pub overdrive: bool,
    pub touchpad_locked: bool,
    pub winkey_disabled: bool,
    pub fn_lock: bool,
    pub flip_to_start: bool,
    pub instant_boot_ac: bool,
    pub instant_boot_usb_pd: bool,
    pub white_kb: WhiteKbBacklight,
    pub fan_full_speed: bool,
    pub autorun_enabled: bool,

    pub ac_low_wattage: bool,
    pub display: Option<DisplayInfo>,
    pub battery: BatterySnapshot,
    pub sensors: SensorSample,
    pub cpu_temp_history: Vec<f32>,
    pub gpu_temp_history: Vec<f32>,
    pub cpu_usage_history: Vec<f32>,
    pub power_plans: Vec<WindowsPowerPlan>,
    pub godmode_caps: GodModeCapabilities,

    pub last_toast: Option<(String, Instant)>,
    pub last_error: Option<String>,
}

impl Default for HardwareSnapshot {
    fn default() -> Self {
        Self {
            initialized: false,
            machine: MachineInfo::default(),
            supports_godmode: false,
            supports_ai_mode: false,
            supports_gsync: false,
            supports_igpu_mode: false,
            supports_overdrive: false,
            supports_touchpad: false,
            supports_winkey: false,
            supports_flip_to_start: false,
            supports_instant_boot: false,
            supports_white_kb: false,
            supports_energy_drv: false,
            power_mode: PowerMode::Balance,
            ai_mode_enabled: false,
            hybrid_mode: HybridMode::On,
            pending_reboot_for_gpu: false,
            battery_mode: BatteryMode::Normal,
            always_on_usb: AlwaysOnUsbMode::Off,
            overdrive: false,
            touchpad_locked: false,
            winkey_disabled: false,
            fn_lock: false,
            flip_to_start: false,
            instant_boot_ac: false,
            instant_boot_usb_pd: false,
            white_kb: WhiteKbBacklight::Off,
            fan_full_speed: false,
            autorun_enabled: false,
            ac_low_wattage: false,
            display: None,
            battery: BatterySnapshot::default(),
            sensors: SensorSample::default(),
            cpu_temp_history: Vec::with_capacity(40),
            gpu_temp_history: Vec::with_capacity(40),
            cpu_usage_history: Vec::with_capacity(40),
            power_plans: Vec::new(),
            godmode_caps: GodModeCapabilities::default(),
            last_toast: None,
            last_error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum HwCommand {
    RefreshSensors,
    SetPollingActive(bool),
    SetPollIntervalMs(u64),
    SetPowerMode(PowerMode, Option<String>), // optional mapped Windows Power Plan GUID
    ExternalPowerModeChanged(PowerMode, Option<String>),
    SetAiMode(bool),
    SetHybridMode(HybridMode),
    SetBatteryMode(BatteryMode),
    SetAlwaysOnUsb(AlwaysOnUsbMode),
    SetOverDrive(bool),
    SetTouchpadLock(bool),
    SetWinKeyLock(bool),
    SetFnLock(bool),
    SetFlipToStart(bool),
    SetInstantBoot(bool, bool),
    SetWhiteKb(WhiteKbBacklight),
    SetRefreshRate(u32),
    SetHdr(bool),
    SetFanFullSpeed(bool),
    ApplyGodMode(GodModePreset),
    SetWindowsPowerPlan(String),
    SetAutorun(bool),
    KillGpuProcesses,
    RestartGpu,
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum HwEvent {
    SnapshotUpdated,
    PowerModeChanged(PowerMode),
    OsdMessage(String, String),
}

pub struct HardwareHandle {
    tx: Sender<HwCommand>,
    pub state: Arc<Mutex<HardwareSnapshot>>,
}

impl HardwareHandle {
    pub fn send(&self, cmd: HwCommand) {
        let _ = self.tx.send(cmd);
    }

    pub fn snapshot(&self) -> HardwareSnapshot {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

/// Starts the dedicated low-overhead hardware worker thread.
/// `notify_ui` is called whenever fresh state or an OSD message is ready.
pub fn start_hardware_worker<F>(initial_config: &AppConfig, notify_ui: F) -> HardwareHandle
where
    F: Fn(HwEvent) + Send + Sync + 'static,
{
    let (tx, rx) = mpsc::channel::<HwCommand>();
    let state = Arc::new(Mutex::new(HardwareSnapshot::default()));
    let state_bg = Arc::clone(&state);
    let poll_ms_init = initial_config.sensor_poll_ms.clamp(500, 5000);
    let active_preset = initial_config.active_preset().clone();

    std::thread::Builder::new()
        .name("legionkit-hw-worker".into())
        .spawn(move || {
            run_worker(rx, state_bg, poll_ms_init, active_preset, notify_ui);
        })
        .expect("Failed to spawn hardware worker");

    HardwareHandle { tx, state }
}

struct WorkerCtx {
    wmi: Option<WmiClient>,
    energy: Option<EnergyDriver>,
    battery_reader: BatteryReader,
    cpu_sampler: CpuSampler,
    gpu_backend: GpuBackend,
    cap00: HashSet<u32>,
    kb_uses_wmi: bool,
    cpu_fan_max: i32,
    gpu_fan_max: i32,
}

fn run_worker<F>(
    rx: Receiver<HwCommand>,
    state: Arc<Mutex<HardwareSnapshot>>,
    mut poll_ms: u64,
    mut saved_godmode: GodModePreset,
    notify_ui: F,
) where
    F: Fn(HwEvent) + Send + Sync + 'static,
{
    let wmi = WmiClient::connect().ok();
    let energy = EnergyDriver::open().ok();
    let wmi_max_cpu = wmi.as_ref().and_then(|w| w.get_cpu_max_frequency_mhz());

    let mut ctx = WorkerCtx {
        wmi,
        energy,
        battery_reader: BatteryReader::new(),
        cpu_sampler: CpuSampler::new(wmi_max_cpu),
        gpu_backend: GpuBackend::new(),
        cap00: HashSet::new(),
        kb_uses_wmi: false,
        cpu_fan_max: 5600,
        gpu_fan_max: 5600,
    };

    // Initial full capability + state discovery
    init_discover(&mut ctx, &state);
    notify_ui(HwEvent::SnapshotUpdated);

    let mut polling_active = false;
    let mut last_poll = Instant::now();
    let mut poll_tick: u64 = 0;

    loop {
        let timeout = if polling_active {
            let elapsed = last_poll.elapsed();
            let target = Duration::from_millis(poll_ms);
            target.saturating_sub(elapsed)
        } else {
            // Sleep completely indefinitely when minimized to tray -> 0.00% CPU!
            Duration::from_secs(3600)
        };

        match rx.recv_timeout(timeout) {
            Ok(HwCommand::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(cmd) => {
                handle_command(
                    &mut ctx,
                    &state,
                    cmd,
                    &mut polling_active,
                    &mut poll_ms,
                    &mut saved_godmode,
                    &notify_ui,
                );
                if polling_active && last_poll.elapsed() >= Duration::from_millis(poll_ms) {
                    poll_sensors(&mut ctx, &state, poll_tick);
                    poll_tick = poll_tick.wrapping_add(1);
                    last_poll = Instant::now();
                    notify_ui(HwEvent::SnapshotUpdated);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if polling_active {
                    poll_sensors(&mut ctx, &state, poll_tick);
                    poll_tick = poll_tick.wrapping_add(1);
                    last_poll = Instant::now();
                    notify_ui(HwEvent::SnapshotUpdated);
                }
            }
        }
    }
}

fn init_discover(ctx: &mut WorkerCtx, state: &Arc<Mutex<HardwareSnapshot>>) {
    let mut snap = HardwareSnapshot::default();
    snap.supports_energy_drv = ctx.energy.is_some();
    snap.autorun_enabled = power_plan::is_autorun_enabled();
    snap.power_plans = power_plan::list_power_plans();
    snap.display = display::query_primary_display();
    snap.battery = ctx.battery_reader.read(ctx.energy.as_ref());

    if let Some(wmi) = &ctx.wmi {
        snap.machine = wmi.read_machine_info();
        ctx.cap00 = wmi.read_capability_data_00().into_iter().collect();

        snap.supports_gsync = wmi.is_support_gsync();
        snap.supports_igpu_mode = wmi.is_support_igpu_mode();
        snap.supports_ai_mode = wmi.get_intelligent_sub_mode().is_ok();
        snap.supports_overdrive =
            ctx.cap00.contains(&cap_id::OVERDRIVE) || wmi.gamezone_get_i32("IsSupportOD").unwrap_or(0) > 0;
        snap.supports_touchpad = wmi.gamezone_get_i32("IsSupportDisableTP").unwrap_or(0) > 0;
        snap.supports_winkey = wmi.gamezone_get_i32("IsSupportDisableWinKey").unwrap_or(0) > 0;
        snap.supports_flip_to_start = ctx.cap00.contains(&cap_id::FLIP_TO_START);
        snap.supports_instant_boot = ctx.cap00.contains(&cap_id::INSTANT_BOOT_AC);

        ctx.kb_uses_wmi = wmi.has_white_kb_lighting_wmi();
        snap.supports_white_kb =
            ctx.kb_uses_wmi || ctx.energy.as_ref().is_some_and(|e| e.supports_driver_white_kb());

        let gm = godmode::discover_godmode(wmi);
        ctx.cpu_fan_max = gm.fan_spec.max_rpm as i32;
        ctx.gpu_fan_max = gm.fan_spec.max_rpm as i32;
        snap.supports_godmode = gm.supported
            || (wmi.get_feature_value(cap_id::SUPPORTED_POWER_MODES).unwrap_or(0) & (1 << 16)) != 0;
        snap.godmode_caps = gm;
    }

    refresh_states_into(ctx, &mut snap);
    snap.initialized = true;
    if let Ok(mut g) = state.lock() {
        *g = snap;
    }
}

fn refresh_states_into(ctx: &mut WorkerCtx, snap: &mut HardwareSnapshot) {
    if let Some(wmi) = &ctx.wmi {
        if let Ok(raw) = wmi.get_smart_fan_mode() {
            snap.power_mode = PowerMode::from_wmi_raw(raw);
        }
        if let Ok(ai) = wmi.get_intelligent_sub_mode() {
            snap.ai_mode_enabled = ai != 0;
        }
        let gsync_on = wmi.get_gsync_status().unwrap_or(0) != 0;
        let igpu = if ctx.cap00.contains(&cap_id::IGPU_MODE) {
            wmi.get_feature_value(cap_id::IGPU_MODE).unwrap_or(0)
        } else {
            wmi.gamezone_get_i32("GetIGPUModeStatus").unwrap_or(0)
        };
        snap.hybrid_mode = if gsync_on {
            HybridMode::Off
        } else {
            match igpu {
                1 => HybridMode::OnIGPUOnly,
                2 => HybridMode::OnAuto,
                _ => HybridMode::On,
            }
        };

        if snap.supports_overdrive {
            snap.overdrive = if ctx.cap00.contains(&cap_id::OVERDRIVE) {
                wmi.get_feature_value(cap_id::OVERDRIVE).unwrap_or(0) != 0
            } else {
                wmi.get_od_status_gz().unwrap_or(false)
            };
        }
        if snap.supports_touchpad {
            snap.touchpad_locked = wmi.get_tp_status().unwrap_or(false);
        }
        if snap.supports_winkey {
            snap.winkey_disabled = wmi.get_winkey_status().unwrap_or(false);
        }
        if snap.supports_flip_to_start {
            snap.flip_to_start = wmi.get_feature_value(cap_id::FLIP_TO_START).unwrap_or(0) != 0;
        }
        if snap.supports_instant_boot {
            snap.instant_boot_ac = wmi.get_feature_value(cap_id::INSTANT_BOOT_AC).unwrap_or(0) != 0;
            snap.instant_boot_usb_pd =
                wmi.get_feature_value(cap_id::INSTANT_BOOT_USB_PD).unwrap_or(0) != 0;
        }
        if let Ok(fs) = wmi.get_feature_value(cap_id::FAN_FULL_SPEED) {
            snap.fan_full_speed = fs != 0;
        }
        let fit_oc = wmi.is_ac_fit_for_oc().unwrap_or(true);
        let chg_ok = wmi.get_power_charge_mode().map(|v| v == 1).unwrap_or(true);
        snap.ac_low_wattage = battery::is_ac_online() && !(fit_oc && chg_ok);
        if ctx.kb_uses_wmi {
            if let Ok((_, lvl)) = wmi.get_lighting_status(0) {
                snap.white_kb = match lvl {
                    2 => WhiteKbBacklight::Low,
                    3 => WhiteKbBacklight::High,
                    _ => WhiteKbBacklight::Off,
                };
            }
        }
    }

    if let Some(drv) = &ctx.energy {
        if let Ok(bm) = drv.get_battery_mode() {
            snap.battery_mode = bm;
        }
        if let Ok(usb) = drv.get_always_on_usb() {
            snap.always_on_usb = usb;
        }
        if let Ok(fl) = drv.get_fn_lock() {
            snap.fn_lock = fl;
        }
        if !ctx.kb_uses_wmi && snap.supports_white_kb {
            if let Ok(kb) = drv.get_driver_white_kb() {
                snap.white_kb = kb;
            }
        }
    }

    snap.display = display::query_primary_display();
    snap.battery = ctx.battery_reader.read(ctx.energy.as_ref());
    snap.power_plans = power_plan::list_power_plans();
}

fn poll_sensors(ctx: &mut WorkerCtx, state: &Arc<Mutex<HardwareSnapshot>>, tick: u64) {
    let cpu_usage = ctx.cpu_sampler.sample_usage();
    let (cpu_clk, cpu_max_clk) = ctx.cpu_sampler.sample_clock_mhz();

    let (mut cpu_temp, mut gpu_temp_wmi, mut cpu_fan, mut gpu_fan) = (-1, -1, -1, -1);
    if let Some(wmi) = &ctx.wmi {
        cpu_temp = wmi.get_feature_value(cap_id::CPU_CURRENT_TEMP).unwrap_or(-1);
        gpu_temp_wmi = wmi.get_feature_value(cap_id::GPU_CURRENT_TEMP).unwrap_or(-1);
        cpu_fan = wmi.get_feature_value(cap_id::CPU_CURRENT_FAN_SPEED).unwrap_or(-1);
        gpu_fan = wmi.get_feature_value(cap_id::GPU_CURRENT_FAN_SPEED).unwrap_or(-1);
    }

    // Query active GPU processes every 3rd tick (~4.5s) to keep overhead near zero
    let scan_procs = tick % 3 == 0;
    let mut gpu = ctx.gpu_backend.sample(scan_procs);
    if !scan_procs && gpu.state != nvapi::GpuPowerState::PoweredOff {
        if let Ok(prev) = state.lock() {
            gpu.active_processes = prev.sensors.gpu.active_processes.clone();
        }
    }
    let gpu_temp = if gpu.temperature_c > 0 {
        gpu.temperature_c
    } else {
        gpu_temp_wmi
    };

    // Refresh battery every 2nd tick (~3s)
    let bat = if tick % 2 == 0 {
        Some(ctx.battery_reader.read(ctx.energy.as_ref()))
    } else {
        None
    };

    if let Ok(mut snap) = state.lock() {
        snap.sensors = SensorSample {
            cpu_usage,
            cpu_temp,
            cpu_clock_mhz: cpu_clk,
            cpu_max_clock_mhz: cpu_max_clk,
            cpu_fan_rpm: cpu_fan,
            cpu_fan_max_rpm: ctx.cpu_fan_max,
            gpu_temp,
            gpu_fan_rpm: gpu_fan,
            gpu_fan_max_rpm: ctx.gpu_fan_max,
            gpu,
        };
        if let Some(b) = bat {
            snap.battery = b;
        }
        push_history(&mut snap.cpu_temp_history, cpu_temp.max(0) as f32);
        push_history(&mut snap.gpu_temp_history, gpu_temp.max(0) as f32);
        push_history(&mut snap.cpu_usage_history, cpu_usage.max(0) as f32);
    }
}

fn push_history(vec: &mut Vec<f32>, val: f32) {
    if vec.len() >= 40 {
        vec.remove(0);
    }
    vec.push(val);
}

fn set_toast(state: &Arc<Mutex<HardwareSnapshot>>, msg: impl Into<String>) {
    if let Ok(mut s) = state.lock() {
        s.last_toast = Some((msg.into(), Instant::now()));
        s.last_error = None;
    }
}

fn set_err(state: &Arc<Mutex<HardwareSnapshot>>, msg: impl Into<String>) {
    if let Ok(mut s) = state.lock() {
        let raw = msg.into();
        let trimmed = raw.trim();
        let m = if trimmed.is_empty() {
            "操作失败：系统未返回详细错误信息".to_string()
        } else {
            trimmed.to_string()
        };
        s.last_error = Some(m.clone());
        s.last_toast = Some((format!("⚠ {m}"), Instant::now()));
    }
}

fn handle_command<F>(
    ctx: &mut WorkerCtx,
    state: &Arc<Mutex<HardwareSnapshot>>,
    cmd: HwCommand,
    polling_active: &mut bool,
    poll_ms: &mut u64,
    saved_godmode: &mut GodModePreset,
    notify_ui: &F,
) where
    F: Fn(HwEvent),
{
    match cmd {
        HwCommand::SetPollingActive(active) => {
            *polling_active = active;
            if active {
                // Auto-sync all hardware toggle states + sensors immediately when window wakes
                let mut cur = state.lock().map(|g| g.clone()).unwrap_or_default();
                refresh_states_into(ctx, &mut cur);
                if let Ok(mut g) = state.lock() {
                    *g = cur;
                }
                poll_sensors(ctx, state, 0);
                notify_ui(HwEvent::SnapshotUpdated);
            }
        }
        HwCommand::SetPollIntervalMs(ms) => {
            *poll_ms = ms.clamp(500, 5000);
        }
        HwCommand::RefreshSensors => {
            poll_sensors(ctx, state, 0);
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetPowerMode(mode, mapped_plan) => {
            if matches!(mode, PowerMode::Performance | PowerMode::Custom) && !battery::is_ac_online()
            {
                set_err(state, "未接通电源适配器时无法开启野兽/自定义模式");
                notify_ui(HwEvent::SnapshotUpdated);
                return;
            }
            let res = ctx
                .wmi
                .as_ref()
                .ok_or_else(|| "WMI 未就绪".to_string())
                .and_then(|w| w.set_smart_fan_mode(mode.to_wmi_raw()));
            match res {
                Ok(()) => {
                    if mode == PowerMode::Custom {
                        if let Some(wmi) = &ctx.wmi {
                            let caps = state.lock().map(|s| s.godmode_caps.clone()).unwrap_or_default();
                            if caps.supported {
                                let _ = godmode::apply_godmode_preset(wmi, &caps, saved_godmode);
                            }
                        }
                    }
                    if let Some(guid) = mapped_plan {
                        let _ = power_plan::set_active_power_plan(&guid);
                    }
                    if let Ok(mut s) = state.lock() {
                        s.power_mode = mode;
                        s.power_plans = power_plan::list_power_plans();
                    }
                    set_toast(state, format!("性能模式已切换至：{}", mode.label()));
                    notify_ui(HwEvent::PowerModeChanged(mode));
                    notify_ui(HwEvent::OsdMessage("性能模式".into(), mode.label().into()));
                    notify_ui(HwEvent::SnapshotUpdated);
                }
                Err(e) => {
                    set_err(state, e);
                    notify_ui(HwEvent::SnapshotUpdated);
                }
            }
        }
        HwCommand::ExternalPowerModeChanged(mode, mapped_plan) => {
            if mode == PowerMode::Custom {
                if let Some(wmi) = &ctx.wmi {
                    let caps = state.lock().map(|s| s.godmode_caps.clone()).unwrap_or_default();
                    if caps.supported {
                        let _ = godmode::apply_godmode_preset(wmi, &caps, saved_godmode);
                    }
                }
            }
            if let Some(guid) = mapped_plan {
                let _ = power_plan::set_active_power_plan(&guid);
            }
            if let Ok(mut s) = state.lock() {
                s.power_mode = mode;
                s.power_plans = power_plan::list_power_plans();
            }
            notify_ui(HwEvent::PowerModeChanged(mode));
            notify_ui(HwEvent::OsdMessage("性能模式 (Fn+Q)".into(), mode.label().into()));
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetAiMode(enabled) => {
            if let Some(wmi) = &ctx.wmi {
                match wmi.set_intelligent_sub_mode(if enabled { 1 } else { 0 }) {
                    Ok(()) => {
                        if let Ok(mut s) = state.lock() {
                            s.ai_mode_enabled = enabled;
                        }
                        set_toast(state, if enabled { "已开启均衡 AI 调优" } else { "已关闭均衡 AI 调优" });
                    }
                    Err(e) => set_err(state, e),
                }
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetHybridMode(mode) => {
            if let Some(wmi) = &ctx.wmi {
                let (want_gsync, want_igpu) = match mode {
                    HybridMode::On => (0u32, 0i32),
                    HybridMode::OnIGPUOnly => (0, 1),
                    HybridMode::OnAuto => (0, 2),
                    HybridMode::Off => (1, 0),
                };
                let cur_gsync = wmi.get_gsync_status().unwrap_or(0) as u32;
                let mut reboot_needed = false;
                let mut err_msg = None;

                if cur_gsync != want_gsync {
                    if let Err(e) = wmi.set_gsync_status(want_gsync) {
                        err_msg = Some(e);
                    } else {
                        reboot_needed = true;
                    }
                }
                if err_msg.is_none() && wmi.is_support_igpu_mode() {
                    let res = if ctx.cap00.contains(&cap_id::IGPU_MODE) {
                        wmi.set_feature_value(cap_id::IGPU_MODE, want_igpu)
                    } else {
                        wmi.gamezone_set_u32("SetIGPUModeStatus", "mode", want_igpu as u32)
                    };
                    if let Err(e) = res {
                        if !reboot_needed {
                            err_msg = Some(e);
                        }
                    }
                }

                if let Some(e) = err_msg {
                    set_err(state, e);
                } else {
                    if let Ok(mut s) = state.lock() {
                        s.hybrid_mode = mode;
                        s.pending_reboot_for_gpu |= reboot_needed;
                    }
                    if reboot_needed {
                        set_toast(state, format!("已切换为 {}（需重启电脑生效）", mode.label()));
                    } else {
                        set_toast(state, format!("显卡工作模式已切换至：{}", mode.label()));
                    }
                }
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetBatteryMode(mode) => {
            if let Some(drv) = &ctx.energy {
                match drv.set_battery_mode(mode) {
                    Ok(()) => {
                        if let Ok(mut s) = state.lock() {
                            s.battery_mode = mode;
                        }
                        set_toast(state, format!("电池模式已切换至：{}", mode.label()));
                    }
                    Err(e) => set_err(state, e),
                }
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetAlwaysOnUsb(mode) => {
            if let Some(drv) = &ctx.energy {
                match drv.set_always_on_usb(mode) {
                    Ok(()) => {
                        if let Ok(mut s) = state.lock() {
                            s.always_on_usb = mode;
                        }
                        set_toast(state, format!("关机 USB 供电：{}", mode.label()));
                    }
                    Err(e) => set_err(state, e),
                }
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetOverDrive(enabled) => {
            if let Some(wmi) = &ctx.wmi {
                let res = if ctx.cap00.contains(&cap_id::OVERDRIVE) {
                    wmi.set_feature_value(cap_id::OVERDRIVE, if enabled { 1 } else { 0 })
                } else {
                    wmi.set_od_status_gz(enabled)
                };
                match res {
                    Ok(()) => {
                        if let Ok(mut s) = state.lock() {
                            s.overdrive = enabled;
                        }
                        set_toast(state, if enabled { "已开启屏幕 OverDrive" } else { "已关闭屏幕 OverDrive" });
                    }
                    Err(e) => set_err(state, e),
                }
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetTouchpadLock(locked) => {
            if let Some(wmi) = &ctx.wmi {
                match wmi.set_tp_status(locked) {
                    Ok(()) => {
                        if let Ok(mut s) = state.lock() {
                            s.touchpad_locked = locked;
                        }
                        let msg = if locked { "已锁定触摸板" } else { "已启用触摸板" };
                        set_toast(state, msg);
                        notify_ui(HwEvent::OsdMessage("触摸板".into(), msg.into()));
                    }
                    Err(e) => set_err(state, e),
                }
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetWinKeyLock(disabled) => {
            if let Some(wmi) = &ctx.wmi {
                match wmi.set_winkey_status(disabled) {
                    Ok(()) => {
                        if let Ok(mut s) = state.lock() {
                            s.winkey_disabled = disabled;
                        }
                        set_toast(state, if disabled { "已禁用 Win 键" } else { "已启用 Win 键" });
                    }
                    Err(e) => set_err(state, e),
                }
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetFnLock(locked) => {
            if let Some(drv) = &ctx.energy {
                match drv.set_fn_lock(locked) {
                    Ok(()) => {
                        if let Ok(mut s) = state.lock() {
                            s.fn_lock = locked;
                        }
                        set_toast(state, if locked { "已开启 Fn 锁定" } else { "已关闭 Fn 锁定" });
                    }
                    Err(e) => set_err(state, e),
                }
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetFlipToStart(enabled) => {
            if let Some(wmi) = &ctx.wmi {
                match wmi.set_feature_value(cap_id::FLIP_TO_START, if enabled { 1 } else { 0 }) {
                    Ok(()) => {
                        if let Ok(mut s) = state.lock() {
                            s.flip_to_start = enabled;
                        }
                        set_toast(state, if enabled { "已开启开盖开机" } else { "已关闭开盖开机" });
                    }
                    Err(e) => set_err(state, e),
                }
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetInstantBoot(ac, usb_pd) => {
            if let Some(wmi) = &ctx.wmi {
                let r1 = wmi.set_feature_value(cap_id::INSTANT_BOOT_AC, if ac { 1 } else { 0 });
                let r2 =
                    wmi.set_feature_value(cap_id::INSTANT_BOOT_USB_PD, if usb_pd { 1 } else { 0 });
                if let Err(e) = r1.and(r2) {
                    set_err(state, e);
                } else {
                    if let Ok(mut s) = state.lock() {
                        s.instant_boot_ac = ac;
                        s.instant_boot_usb_pd = usb_pd;
                    }
                    set_toast(state, "已更新接电自动开机设置");
                }
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetWhiteKb(level) => {
            let res = if ctx.kb_uses_wmi {
                let raw_lvl = match level {
                    WhiteKbBacklight::Off => 1,
                    WhiteKbBacklight::Low => 2,
                    WhiteKbBacklight::High => 3,
                };
                ctx.wmi
                    .as_ref()
                    .ok_or_else(|| "WMI 未就绪".to_string())
                    .and_then(|w| w.set_lighting_status(0, 0, raw_lvl))
            } else {
                ctx.energy
                    .as_ref()
                    .ok_or_else(|| "EnergyDrv 未就绪".to_string())
                    .and_then(|e| e.set_driver_white_kb(level))
            };
            match res {
                Ok(()) => {
                    if let Ok(mut s) = state.lock() {
                        s.white_kb = level;
                    }
                    set_toast(state, format!("键盘背光：{}", level.label()));
                    notify_ui(HwEvent::OsdMessage("键盘背光".into(), level.label().into()));
                }
                Err(e) => set_err(state, e),
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetRefreshRate(hz) => {
            let disp = state.lock().ok().and_then(|s| s.display.clone());
            if let Some(d) = disp {
                match display::set_refresh_rate(&d.gdi_device_name, hz) {
                    Ok(()) => {
                        if let Ok(mut s) = state.lock() {
                            s.display = display::query_primary_display();
                        }
                        set_toast(state, format!("刷新率已切换至 {hz} Hz"));
                        notify_ui(HwEvent::OsdMessage("屏幕刷新率".into(), format!("{hz} Hz")));
                    }
                    Err(e) => set_err(state, e),
                }
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetHdr(enabled) => {
            let disp = state.lock().ok().and_then(|s| s.display.clone());
            if let Some(d) = disp {
                match display::set_hdr_enabled(d.adapter_id, d.target_id, enabled) {
                    Ok(()) => {
                        if let Ok(mut s) = state.lock() {
                            s.display = display::query_primary_display();
                        }
                        set_toast(state, if enabled { "已开启 HDR" } else { "已关闭 HDR" });
                    }
                    Err(e) => set_err(state, e),
                }
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetFanFullSpeed(enabled) => {
            if let Some(wmi) = &ctx.wmi {
                match wmi.set_feature_value(cap_id::FAN_FULL_SPEED, if enabled { 1 } else { 0 }) {
                    Ok(()) => {
                        saved_godmode.fan_full_speed = enabled;
                        if let Ok(mut s) = state.lock() {
                            s.fan_full_speed = enabled;
                        }
                        set_toast(state, if enabled { "已开启风扇全速 (狂暴散热)" } else { "已关闭风扇全速" });
                    }
                    Err(e) => set_err(state, e),
                }
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::ApplyGodMode(preset) => {
            *saved_godmode = preset.clone();
            if let Some(wmi) = &ctx.wmi {
                let (cur_mode, caps) = state
                    .lock()
                    .map(|s| (s.power_mode, s.godmode_caps.clone()))
                    .unwrap_or((PowerMode::Balance, GodModeCapabilities::default()));
                // Switch into Custom mode first if not already in it
                if cur_mode != PowerMode::Custom {
                    if !battery::is_ac_online() {
                        set_err(state, "未接通电源适配器时无法激活自定义性能模式");
                        notify_ui(HwEvent::SnapshotUpdated);
                        return;
                    }
                    if let Err(e) = wmi.set_smart_fan_mode(PowerMode::Custom.to_wmi_raw()) {
                        set_err(state, e);
                        notify_ui(HwEvent::SnapshotUpdated);
                        return;
                    }
                }
                match godmode::apply_godmode_preset(wmi, &caps, &preset) {
                    Ok(()) => {
                        if let Ok(mut s) = state.lock() {
                            s.power_mode = PowerMode::Custom;
                            s.fan_full_speed = preset.fan_full_speed;
                            for p in &mut s.godmode_caps.params {
                                if let Some(&v) = preset.values.get(&p.key) {
                                    p.value = p.clamp_snap(v);
                                }
                            }
                        }
                        set_toast(state, format!("已应用自定义配置「{}」", preset.name));
                        notify_ui(HwEvent::PowerModeChanged(PowerMode::Custom));
                        notify_ui(HwEvent::OsdMessage("自定义模式".into(), preset.name));
                    }
                    Err(e) => set_err(state, e),
                }
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetWindowsPowerPlan(guid) => {
            match power_plan::set_active_power_plan(&guid) {
                Ok(()) => {
                    if let Ok(mut s) = state.lock() {
                        s.power_plans = power_plan::list_power_plans();
                    }
                    set_toast(state, "已切换 Windows 电源计划");
                }
                Err(e) => set_err(state, e),
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::SetAutorun(enable) => {
            match power_plan::set_autorun_enabled(enable) {
                Ok(()) => {
                    if let Ok(mut s) = state.lock() {
                        s.autorun_enabled = enable;
                    }
                    set_toast(state, if enable { "已开启开机自启（后台静默）" } else { "已关闭开机自启" });
                }
                Err(e) => set_err(state, e),
            }
            notify_ui(HwEvent::SnapshotUpdated);
        }
        HwCommand::KillGpuProcesses => {
            let is_dgpu_only = state
                .lock()
                .map(|s| s.hybrid_mode == HybridMode::Off)
                .unwrap_or(false);
            if is_dgpu_only {
                set_toast(state, "当前为独显直连模式，仅混合模式下支持休眠独显");
                notify_ui(HwEvent::SnapshotUpdated);
                return;
            }
            match ctx.gpu_backend.kill_active_processes() {
                Ok(n) => {
                    poll_sensors(ctx, state, 0);
                    let msg = if n > 0 {
                        format!("已结束 {n} 个占用独显的进程")
                    } else {
                        "当前无用户进程占用独显".into()
                    };
                    set_toast(state, msg.clone());
                    notify_ui(HwEvent::OsdMessage("强制休眠独显".into(), msg));
                    notify_ui(HwEvent::SnapshotUpdated);
                }
                Err(e) => {
                    set_err(state, e);
                    notify_ui(HwEvent::SnapshotUpdated);
                }
            }
        }
        HwCommand::RestartGpu => match ctx.gpu_backend.restart_gpu_device() {
            Ok(_) => {
                poll_sensors(ctx, state, 0);
                set_toast(state, "已重启独显设备");
                notify_ui(HwEvent::OsdMessage("独显控制".into(), "已重启独显设备".into()));
                notify_ui(HwEvent::SnapshotUpdated);
            }
            Err(e) => {
                set_err(state, e);
                notify_ui(HwEvent::SnapshotUpdated);
            }
        },
        HwCommand::Shutdown => {}
    }
}
