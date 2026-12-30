#![windows_subsystem = "windows"]

mod automation;
mod config;
mod hardware;
mod osd;
mod tray;
mod ui;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, LPARAM, WPARAM};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--self-test") {
        let out_path = args
            .get(pos + 1)
            .cloned()
            .unwrap_or_else(|| "legionkit_selftest.txt".into());
        run_self_test(&out_path);
        return;
    }
    let start_minimized = args.iter().any(|a| a == "--minimized" || a == "-m");

    // Single-instance check: only defer to an existing instance if its live window actually exists!
    let cls: Vec<u16> = ui::WINDOW_CLASS_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        if let Ok(existing) = FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) {
            if !existing.is_invalid() {
                let _ = PostMessageW(existing, ui::WM_APP_SHOW_EXISTING, WPARAM(0), LPARAM(0));
                return;
            }
        }
    }
    let mutex_name: Vec<u16> = "Global\\HanKuCha_LegionKit_SingleInstance_v2\0"
        .encode_utf16()
        .collect();
    let _guard = unsafe { CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            if let Ok(existing) = FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) {
                if !existing.is_invalid() {
                    let _ = PostMessageW(existing, ui::WM_APP_SHOW_EXISTING, WPARAM(0), LPARAM(0));
                    return;
                }
            }
        }
    }

    if let Err(err) = ui::run_app(start_minimized) {
        let msg: Vec<u16> = format!("LegionKit 启动失败:\n{err}\0")
            .encode_utf16()
            .collect();
        let cap: Vec<u16> = "LegionKit\0".encode_utf16().collect();
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::MessageBoxW(
                None,
                PCWSTR(msg.as_ptr()),
                PCWSTR(cap.as_ptr()),
                windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR,
            );
        }
    }
}

fn run_self_test(out_path: &str) {
    use std::io::Write;
    use std::time::Instant;

    let _ = std::fs::write(out_path, "");
    let log = |line: String| {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(out_path) {
            let _ = writeln!(f, "{line}");
            let _ = f.flush();
        }
    };

    let t0 = Instant::now();
    log("=== LegionKit Read-Only Hardware Self-Test ===".into());
    let cfg = config::AppConfig::load_or_init();
    log(format!(
        "1. Config loaded in {:.2} ms (imported_from_llt={})",
        t0.elapsed().as_secs_f64() * 1000.0,
        cfg.imported_from_llt
    ));

    let tw = Instant::now();
    match hardware::wmi_client::WmiClient::connect() {
        Ok(wmi) => {
            log(format!("2. WMI connected & cached in {:.2} ms", tw.elapsed().as_secs_f64() * 1000.0));
            let mi = wmi.read_machine_info();
            log(format!(
                "3. Machine: {} {} | BIOS {} | CPU={} | GPU={} | RAM={}GB | SmartFan=v{}",
                mi.system_family, mi.model, mi.bios_version, mi.cpu_name, mi.gpu_name, mi.ram_gb, mi.smart_fan_version
            ));

            let t_call = Instant::now();
            let pm = wmi.get_smart_fan_mode().ok().map(hardware::PowerMode::from_wmi_raw);
            let cpu_t = wmi.get_feature_value(hardware::wmi_client::cap_id::CPU_CURRENT_TEMP).ok();
            let gpu_t = wmi.get_feature_value(hardware::wmi_client::cap_id::GPU_CURRENT_TEMP).ok();
            let cpu_f = wmi.get_feature_value(hardware::wmi_client::cap_id::CPU_CURRENT_FAN_SPEED).ok();
            let gpu_f = wmi.get_feature_value(hardware::wmi_client::cap_id::GPU_CURRENT_FAN_SPEED).ok();
            let call_ms = t_call.elapsed().as_secs_f64() * 1000.0;
            log(format!(
                "4. 5 cached WMI ExecMethod calls took {:.2} ms total ({:.2} ms/call): mode={:?}, cpu={}C/{}RPM, gpu={}C/{}RPM",
                call_ms, call_ms / 5.0, pm,
                cpu_t.unwrap_or(-1), cpu_f.unwrap_or(-1),
                gpu_t.unwrap_or(-1), gpu_f.unwrap_or(-1)
            ));
            let gm = hardware::godmode::discover_godmode(&wmi);
            log(format!(
                "5. GodMode supported={} | params={} | fan_max={} RPM | speeds={:?}",
                gm.supported, gm.params.len(), gm.fan_spec.max_rpm, gm.fan_spec.speeds_rpm
            ));
            for p in &gm.params {
                log(format!("  - {} ({}): cur={} def={} [{}-{} step={} discrete={:?}]",
                    p.label, p.key, p.value, p.default_value, p.min, p.max, p.step, p.discrete_steps));
            }
            log(format!("6. WhiteKB WMI={:?}, get_lighting(0)={:?}", wmi.has_white_kb_lighting_wmi(), wmi.get_lighting_status(0)));
            log(format!("7. OverDrive={:?}, TP={:?}, WinKey={:?}, FlipToStart={:?}, GSync={:?}",
                wmi.get_feature_value(hardware::wmi_client::cap_id::OVERDRIVE),
                wmi.get_tp_status(),
                wmi.get_winkey_status(),
                wmi.get_feature_value(hardware::wmi_client::cap_id::FLIP_TO_START),
                wmi.get_gsync_status()));
        }
        Err(e) => {
            log(format!("WMI ERROR: {e}"));
        }
    }

    log("8. Testing EnergyDrv...".into());
    match hardware::energy_drv::EnergyDriver::open() {
        Ok(drv) => {
            log(format!(
                "8a. EnergyDrv OK: battery_mode={:?}, always_on_usb={:?}, fn_lock={:?}, extra={:?}",
                drv.get_battery_mode(),
                drv.get_always_on_usb(),
                drv.get_fn_lock(),
                drv.get_lenovo_battery_extra()
            ));
            let mut br = hardware::battery::BatteryReader::new();
            let b = br.read(Some(&drv));
            log(format!(
                "8b. Battery: {}%, ac={}, rate={:.2}W, {}/{} mWh (design {} mWh, health {:.1}%), cycles={}, temp={:?}",
                b.percent, b.ac_online, b.rate_watts(), b.capacity_mwh, b.full_charge_mwh, b.design_capacity_mwh,
                b.health_percent(), b.cycle_count, b.temperature_c
            ));
        }
        Err(e) => {
            log(format!("EnergyDrv ERROR: {e}"));
        }
    }

    log("9. Testing Display...".into());
    let disp = hardware::display::query_primary_display();
    log(format!("9a. Display: {:?}", disp));

    log("10. Testing GPU (NVAPI/NVML)...".into());
    let mut gpu = hardware::nvapi::GpuBackend::new();
    let gs = gpu.sample(true);
    log(format!(
        "10a. GPU: state={:?}, name='{}', pstate={}, util={}%, clk={}MHz, temp={}C, power={:.1}W/{:.0}W, procs={:?}",
        gs.state, gs.name, gs.pstate, gs.utilization, gs.core_clock_mhz, gs.temperature_c,
        gs.power_watts, gs.power_limit_watts, gs.active_processes
    ));

    log("11. Testing PowerPlans...".into());
    let plans = hardware::power_plan::list_power_plans();
    log(format!("11a. PowerPlans ({}): {:?}", plans.len(), plans));
    log(format!("Total self-test elapsed: {:.2} ms", t0.elapsed().as_secs_f64() * 1000.0));
}
