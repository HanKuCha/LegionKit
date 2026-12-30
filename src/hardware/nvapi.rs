#![allow(non_snake_case, non_camel_case_types)]

use libloading::Library;
use std::collections::HashSet;
use std::ffi::{c_char, c_void, CStr};
use std::os::windows::process::CommandExt;
use std::process::Command;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const NVAPI_OK: i32 = 0;
const NVAPI_GPU_NOT_POWERED: i32 = -163;

// NVAPI QueryInterface function IDs
const ID_NVAPI_INITIALIZE: u32 = 0x0150_E828;
const ID_NVAPI_UNLOAD: u32 = 0xD22B_DD7E;
const ID_NVAPI_ENUM_PHYSICAL_GPUS: u32 = 0xE5AC_921F;
const ID_NVAPI_GPU_GET_CURRENT_PSTATE: u32 = 0x927D_A4F6;
const ID_NVAPI_GPU_GET_FULL_NAME: u32 = 0xCEEE_8E9F;
const ID_NVAPI_GPU_GET_PCI_IDENTIFIERS: u32 = 0x2DDF_B66E;

type QueryInterfaceFn = unsafe extern "C" fn(u32) -> *const c_void;
type NvInitFn = unsafe extern "C" fn() -> i32;
type NvUnloadFn = unsafe extern "C" fn() -> i32;
type NvEnumPhysicalGpusFn = unsafe extern "C" fn(*mut *mut c_void, *mut u32) -> i32;
type NvGetCurrentPstateFn = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;
type NvGetFullNameFn = unsafe extern "C" fn(*mut c_void, *mut c_char) -> i32;
type NvGetPciIdsFn = unsafe extern "C" fn(*mut c_void, *mut u32, *mut u32, *mut u32, *mut u32) -> i32;

// NVML FFI types
type NvmlReturn = u32;
type NvmlDevice = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct NvmlUtilization {
    gpu: u32,
    memory: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct NvmlProcessInfo {
    pid: u32,
    used_gpu_memory: u64,
    gpu_instance_id: u32,
    compute_instance_id: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuPowerState {
    NotFound,
    PoweredOff,
    Active,
    Inactive,
}

#[derive(Debug, Clone)]
pub struct GpuProcess {
    pub pid: u32,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct GpuSnapshot {
    pub state: GpuPowerState,
    pub name: String,
    pub pstate: String,
    pub utilization: i32,
    pub core_clock_mhz: i32,
    pub max_core_clock_mhz: i32,
    pub mem_clock_mhz: i32,
    pub max_mem_clock_mhz: i32,
    pub temperature_c: i32,
    pub power_watts: f32,
    pub power_limit_watts: f32,
    pub active_processes: Vec<GpuProcess>,
    pub pci_vendor_dev: Option<(u16, u16)>,
}

impl Default for GpuSnapshot {
    fn default() -> Self {
        Self {
            state: GpuPowerState::NotFound,
            name: String::new(),
            pstate: String::new(),
            utilization: -1,
            core_clock_mhz: -1,
            max_core_clock_mhz: -1,
            mem_clock_mhz: -1,
            max_mem_clock_mhz: -1,
            temperature_c: -1,
            power_watts: -1.0,
            power_limit_watts: -1.0,
            active_processes: Vec::new(),
            pci_vendor_dev: None,
        }
    }
}

struct NvapiFns {
    _lib: Library,
    unload: Option<NvUnloadFn>,
    enum_gpus: NvEnumPhysicalGpusFn,
    get_pstate: NvGetCurrentPstateFn,
    get_full_name: Option<NvGetFullNameFn>,
    get_pci_ids: Option<NvGetPciIdsFn>,
}

impl Drop for NvapiFns {
    fn drop(&mut self) {
        if let Some(unload) = self.unload {
            unsafe {
                let _ = unload();
            }
        }
    }
}

struct NvmlFns {
    _lib: Library,
    shutdown: unsafe extern "C" fn() -> NvmlReturn,
    get_handle_by_index: unsafe extern "C" fn(u32, *mut NvmlDevice) -> NvmlReturn,
    get_name: unsafe extern "C" fn(NvmlDevice, *mut c_char, u32) -> NvmlReturn,
    get_temp: unsafe extern "C" fn(NvmlDevice, u32, *mut u32) -> NvmlReturn,
    get_util: unsafe extern "C" fn(NvmlDevice, *mut NvmlUtilization) -> NvmlReturn,
    get_clock: unsafe extern "C" fn(NvmlDevice, u32, *mut u32) -> NvmlReturn,
    get_max_clock: unsafe extern "C" fn(NvmlDevice, u32, *mut u32) -> NvmlReturn,
    get_power_usage: unsafe extern "C" fn(NvmlDevice, *mut u32) -> NvmlReturn,
    get_power_limit: unsafe extern "C" fn(NvmlDevice, *mut u32) -> NvmlReturn,
    get_gfx_procs: Option<unsafe extern "C" fn(NvmlDevice, *mut u32, *mut NvmlProcessInfo) -> NvmlReturn>,
    get_cmp_procs: Option<unsafe extern "C" fn(NvmlDevice, *mut u32, *mut NvmlProcessInfo) -> NvmlReturn>,
}

impl Drop for NvmlFns {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.shutdown)();
        }
    }
}

/// Persistent NVAPI + NVML backend.
/// Checks dGPU power state via NVAPI FIRST so it NEVER wakes a sleeping Optimus dGPU.
pub struct GpuBackend {
    nvapi: Option<NvapiFns>,
    nvml: Option<NvmlFns>,
    cached_name: String,
    cached_pci: Option<(u16, u16)>,
}

unsafe impl Send for GpuBackend {}

impl GpuBackend {
    pub fn new() -> Self {
        let nvapi = load_nvapi();
        Self {
            nvapi,
            nvml: None, // lazily loaded only when dGPU is confirmed powered on!
            cached_name: String::new(),
            cached_pci: None,
        }
    }

    fn ensure_nvml(&mut self) -> Option<&NvmlFns> {
        if self.nvml.is_none() {
            self.nvml = load_nvml();
        }
        self.nvml.as_ref()
    }

    pub fn sample(&mut self, query_processes: bool) -> GpuSnapshot {
        let mut snap = GpuSnapshot::default();
        let Some(nvapi) = &self.nvapi else {
            return snap;
        };

        let mut handles: [*mut c_void; 64] = [std::ptr::null_mut(); 64];
        let mut count: u32 = 0;
        let rc = unsafe { (nvapi.enum_gpus)(handles.as_mut_ptr(), &mut count) };
        if rc != NVAPI_OK || count == 0 || handles[0].is_null() {
            snap.state = GpuPowerState::NotFound;
            return snap;
        }
        let gpu = handles[0];

        // 1. Check P-state via NVAPI — returns NVAPI_GPU_NOT_POWERED (-163) WITHOUT waking dGPU!
        let mut pstate: u32 = 16;
        let ps_rc = unsafe { (nvapi.get_pstate)(gpu, &mut pstate) };
        if ps_rc == NVAPI_GPU_NOT_POWERED {
            snap.state = GpuPowerState::PoweredOff;
            snap.name = self.cached_name.clone();
            snap.pstate = "已休眠".into();
            snap.pci_vendor_dev = self.cached_pci;
            return snap;
        }

        snap.pstate = if ps_rc == NVAPI_OK && pstate <= 15 {
            format!("P{pstate}")
        } else {
            "运行中".into()
        };

        // 2. Cache GPU name & PCI IDs once
        if self.cached_name.is_empty() {
            if let Some(get_name) = nvapi.get_full_name {
                let mut buf = [0 as c_char; 64];
                if unsafe { get_name(gpu, buf.as_mut_ptr()) } == NVAPI_OK {
                    let s = unsafe { CStr::from_ptr(buf.as_ptr()) }
                        .to_string_lossy()
                        .trim()
                        .to_string();
                    if !s.is_empty() {
                        self.cached_name = s;
                    }
                }
            }
        }
        if self.cached_pci.is_none() {
            if let Some(get_pci) = nvapi.get_pci_ids {
                let (mut dev_id, mut sub, mut rev, mut ext) = (0u32, 0u32, 0u32, 0u32);
                if unsafe { get_pci(gpu, &mut dev_id, &mut sub, &mut rev, &mut ext) } == NVAPI_OK {
                    let ven = (dev_id & 0xFFFF) as u16;
                    let dev = ((dev_id >> 16) & 0xFFFF) as u16;
                    self.cached_pci = Some((ven, dev));
                }
            }
        }
        snap.name = self.cached_name.clone();
        snap.pci_vendor_dev = self.cached_pci;

        // 3. Query telemetry & active processes via official NVML C ABI
        let mut proc_ids: HashSet<u32> = HashSet::new();
        let mut procs = Vec::new();
        let mut discovered_name: Option<String> = None;
        if let Some(nvml) = self.ensure_nvml() {
            let mut dev: NvmlDevice = std::ptr::null_mut();
            if unsafe { (nvml.get_handle_by_index)(0, &mut dev) } == 0 && !dev.is_null() {
                if snap.name.is_empty() {
                    let mut buf = [0 as c_char; 96];
                    if unsafe { (nvml.get_name)(dev, buf.as_mut_ptr(), 96) } == 0 {
                        let s = unsafe { CStr::from_ptr(buf.as_ptr()) }
                            .to_string_lossy()
                            .trim()
                            .to_string();
                        discovered_name = Some(s.clone());
                        snap.name = s;
                    }
                }
                let mut temp = 0u32;
                if unsafe { (nvml.get_temp)(dev, 0, &mut temp) } == 0 {
                    snap.temperature_c = temp as i32;
                }
                let mut util = NvmlUtilization::default();
                if unsafe { (nvml.get_util)(dev, &mut util) } == 0 {
                    snap.utilization = util.gpu.min(100) as i32;
                }
                let mut clk = 0u32;
                if unsafe { (nvml.get_clock)(dev, 0, &mut clk) } == 0 {
                    snap.core_clock_mhz = clk as i32;
                }
                if unsafe { (nvml.get_max_clock)(dev, 0, &mut clk) } == 0 {
                    snap.max_core_clock_mhz = clk as i32;
                }
                if unsafe { (nvml.get_clock)(dev, 2, &mut clk) } == 0 {
                    snap.mem_clock_mhz = clk as i32;
                }
                if unsafe { (nvml.get_max_clock)(dev, 2, &mut clk) } == 0 {
                    snap.max_mem_clock_mhz = clk as i32;
                }
                let mut power_mw = 0u32;
                if unsafe { (nvml.get_power_usage)(dev, &mut power_mw) } == 0 {
                    snap.power_watts = power_mw as f32 / 1000.0;
                }
                let mut limit_mw = 0u32;
                if unsafe { (nvml.get_power_limit)(dev, &mut limit_mw) } == 0 {
                    snap.power_limit_watts = limit_mw as f32 / 1000.0;
                }

                // Supplement process list from NVML if NVAPI returned none
                if query_processes && procs.is_empty() {
                    let pid_names = snapshot_process_names();
                    for func in [nvml.get_gfx_procs, nvml.get_cmp_procs].into_iter().flatten() {
                        let mut count = 64u32;
                        let mut infos = vec![NvmlProcessInfo::default(); 64];
                        let r = unsafe { func(dev, &mut count, infos.as_mut_ptr()) };
                        if r == 0 {
                            for info in infos.iter().take(count as usize) {
                                let name = pid_names
                                    .get(&info.pid)
                                    .cloned()
                                    .unwrap_or_else(|| format!("PID {}", info.pid));
                                if !is_excluded_gpu_proc(&name) && proc_ids.insert(info.pid) {
                                    procs.push(GpuProcess {
                                        pid: info.pid,
                                        name,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some(name) = discovered_name {
            self.cached_name = name;
        }

        snap.state = if !procs.is_empty() || snap.utilization > 2 {
            GpuPowerState::Active
        } else {
            GpuPowerState::Inactive
        };
        snap.active_processes = procs;
        snap
    }

    /// Force-kill all user processes currently holding the NVIDIA dGPU (强制休眠独显).
    pub fn kill_active_processes(&mut self) -> Result<usize, String> {
        let snap = self.sample(true);
        if snap.state == GpuPowerState::PoweredOff {
            return Ok(0);
        }
        let my_pid = std::process::id();
        let mut killed = 0usize;
        for proc_info in &snap.active_processes {
            if proc_info.pid == my_pid || proc_info.pid <= 4 {
                continue;
            }
            unsafe {
                if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, proc_info.pid) {
                    if TerminateProcess(h, 1).is_ok() {
                        killed += 1;
                    }
                    let _ = CloseHandle(h);
                }
            }
        }
        Ok(killed)
    }

    /// Restart the NVIDIA dGPU device via `pnputil /restart-device` to reset stuck Optimus wake locks.
    pub fn restart_gpu_device(&mut self) -> Result<String, String> {
        let snap = self.sample(false);
        let pattern = if let Some((ven, dev)) = snap.pci_vendor_dev {
            format!("PCI\\VEN_{ven:04X}&DEV_{dev:04X}")
        } else {
            "PCI\\VEN_10DE".to_string()
        };

        let out = Command::new("pnputil")
            .args(["/enum-devices", "/class", "Display", "/connected"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("pnputil enum failed: {e}"))?;
        let text = String::from_utf8_lossy(&out.stdout);
        let instance_id = text
            .lines()
            .find_map(|line| {
                let trimmed = line.trim();
                let upper = trimmed.to_ascii_uppercase();
                if upper.contains(&pattern) {
                    // Take token after first ':'
                    trimmed.split_once(':').map(|(_, rhs)| rhs.trim().to_string())
                } else {
                    None
                }
            })
            .ok_or_else(|| "未找到可重启的 NVIDIA 独显设备实例".to_string())?;

        let restart = Command::new("pnputil")
            .args(["/restart-device", &instance_id])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("pnputil restart failed: {e}"))?;

        if restart.status.success() {
            Ok(instance_id)
        } else {
            Err(format!(
                "重启独显失败: {}",
                String::from_utf8_lossy(&restart.stdout).trim()
            ))
        }
    }
}

fn is_excluded_gpu_proc(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "dwm.exe"
            | "explorer.exe"
            | "csrss.exe"
            | "winlogon.exe"
            | "system"
            | "legionkit.exe"
            | "nvcontainer.exe"
            | "nvidia overlay.exe"
            | "nvsphelper64.exe"
            | "startmenuexperiencehost.exe"
            | "searchhost.exe"
            | "shellexperiencehost.exe"
            | "shellhost.exe"
            | "textinputhost.exe"
            | "lockapp.exe"
            | "tabtip.exe"
            | "crossdeviceresume.exe"
            | "applicationframehost.exe"
            | "sihost.exe"
            | "ctfmon.exe"
            | "hipsdaemon.exe"
    )
}

fn snapshot_process_names() -> std::collections::HashMap<u32, String> {
    let mut map = std::collections::HashMap::new();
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
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                map.insert(entry.th32ProcessID, name);
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    map
}

fn load_nvapi() -> Option<NvapiFns> {
    unsafe {
        let lib = Library::new("nvapi64.dll").ok()?;
        let qi: QueryInterfaceFn = *lib.get(b"nvapi_QueryInterface\0").ok()?;

        let init_ptr = qi(ID_NVAPI_INITIALIZE);
        if init_ptr.is_null() {
            return None;
        }
        let init: NvInitFn = std::mem::transmute(init_ptr);
        if init() != NVAPI_OK {
            return None;
        }

        let enum_ptr = qi(ID_NVAPI_ENUM_PHYSICAL_GPUS);
        let pstate_ptr = qi(ID_NVAPI_GPU_GET_CURRENT_PSTATE);
        if enum_ptr.is_null() || pstate_ptr.is_null() {
            return None;
        }

        let unload_ptr = qi(ID_NVAPI_UNLOAD);
        let name_ptr = qi(ID_NVAPI_GPU_GET_FULL_NAME);
        let pci_ptr = qi(ID_NVAPI_GPU_GET_PCI_IDENTIFIERS);

        Some(NvapiFns {
            _lib: lib,
            unload: if unload_ptr.is_null() {
                None
            } else {
                Some(std::mem::transmute(unload_ptr))
            },
            enum_gpus: std::mem::transmute(enum_ptr),
            get_pstate: std::mem::transmute(pstate_ptr),
            get_full_name: if name_ptr.is_null() {
                None
            } else {
                Some(std::mem::transmute(name_ptr))
            },
            get_pci_ids: if pci_ptr.is_null() {
                None
            } else {
                Some(std::mem::transmute(pci_ptr))
            },
        })
    }
}

fn load_nvml() -> Option<NvmlFns> {
    unsafe {
        let lib = Library::new("nvml.dll").ok()?;
        let init: unsafe extern "C" fn() -> NvmlReturn = *lib.get(b"nvmlInit_v2\0").ok()?;
        if init() != 0 {
            return None;
        }
        let shutdown = *lib.get(b"nvmlShutdown\0").ok()?;
        let get_handle_by_index = *lib.get(b"nvmlDeviceGetHandleByIndex_v2\0").ok()?;
        let get_name = *lib.get(b"nvmlDeviceGetName\0").ok()?;
        let get_temp = *lib.get(b"nvmlDeviceGetTemperature\0").ok()?;
        let get_util = *lib.get(b"nvmlDeviceGetUtilizationRates\0").ok()?;
        let get_clock = *lib.get(b"nvmlDeviceGetClockInfo\0").ok()?;
        let get_max_clock = *lib.get(b"nvmlDeviceGetMaxClockInfo\0").ok()?;
        let get_power_usage = *lib.get(b"nvmlDeviceGetPowerUsage\0").ok()?;
        let get_power_limit = *lib.get(b"nvmlDeviceGetPowerManagementLimit\0").ok()?;
        let get_gfx_procs = lib
            .get(b"nvmlDeviceGetGraphicsRunningProcesses_v3\0")
            .ok()
            .map(|s| *s);
        let get_cmp_procs = lib
            .get(b"nvmlDeviceGetComputeRunningProcesses_v3\0")
            .ok()
            .map(|s| *s);

        Some(NvmlFns {
            _lib: lib,
            shutdown,
            get_handle_by_index,
            get_name,
            get_temp,
            get_util,
            get_clock,
            get_max_clock,
            get_power_usage,
            get_power_limit,
            get_gfx_procs,
            get_cmp_procs,
        })
    }
}
