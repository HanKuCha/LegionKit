#![allow(non_snake_case, non_camel_case_types)]

use libloading::Library;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Power::{CallNtPowerInformation, ProcessorInformation};
use windows::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows::Win32::System::Threading::GetSystemTimes;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcessorPowerInformation {
    number: u32,
    max_mhz: u32,
    current_mhz: u32,
    mhz_limit: u32,
    max_idle_state: u32,
    current_idle_state: u32,
}

const PDH_FMT_DOUBLE: u32 = 0x0000_0200;

#[repr(C)]
#[derive(Clone, Copy)]
union PdhFmtValueUnion {
    long_value: i32,
    double_value: f64,
    large_value: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PdhFmtCounterValue {
    cstatus: u32,
    _pad: u32,
    u: PdhFmtValueUnion,
}

type PdhOpenQueryWFn = unsafe extern "system" fn(*const u16, usize, *mut *mut c_void) -> u32;
type PdhAddEnglishCounterWFn =
    unsafe extern "system" fn(*mut c_void, *const u16, usize, *mut *mut c_void) -> u32;
type PdhCollectQueryDataFn = unsafe extern "system" fn(*mut c_void) -> u32;
type PdhGetFormattedCounterValueFn =
    unsafe extern "system" fn(*mut c_void, u32, *mut u32, *mut PdhFmtCounterValue) -> u32;
type PdhCloseQueryFn = unsafe extern "system" fn(*mut c_void) -> u32;

struct PdhPerfCounter {
    _lib: Library,
    query: *mut c_void,
    counter: *mut c_void,
    collect: PdhCollectQueryDataFn,
    get_val: PdhGetFormattedCounterValueFn,
    close: PdhCloseQueryFn,
}

unsafe impl Send for PdhPerfCounter {}

impl PdhPerfCounter {
    fn open() -> Option<Self> {
        unsafe {
            let lib = Library::new("pdh.dll").ok()?;
            let open_query: PdhOpenQueryWFn = *lib.get(b"PdhOpenQueryW\0").ok()?;
            let add_counter: PdhAddEnglishCounterWFn =
                *lib.get(b"PdhAddEnglishCounterW\0").ok()?;
            let collect: PdhCollectQueryDataFn = *lib.get(b"PdhCollectQueryData\0").ok()?;
            let get_val: PdhGetFormattedCounterValueFn =
                *lib.get(b"PdhGetFormattedCounterValue\0").ok()?;
            let close: PdhCloseQueryFn = *lib.get(b"PdhCloseQuery\0").ok()?;

            let mut query: *mut c_void = ptr::null_mut();
            if open_query(ptr::null(), 0, &mut query) != 0 || query.is_null() {
                return None;
            }
            let path: Vec<u16> = "\\Processor Information(_Total)\\% Processor Performance\0"
                .encode_utf16()
                .collect();
            let mut counter: *mut c_void = ptr::null_mut();
            if add_counter(query, path.as_ptr(), 0, &mut counter) != 0 || counter.is_null() {
                let _ = close(query);
                return None;
            }
            // Prime first sample
            let _ = collect(query);
            Some(Self {
                _lib: lib,
                query,
                counter,
                collect,
                get_val,
                close,
            })
        }
    }

    /// Returns `% Processor Performance` (e.g., 60.0 = 60% of base clock, 215.0 = 215% turbo).
    fn sample_perf_pct(&self) -> Option<f64> {
        unsafe {
            if (self.collect)(self.query) != 0 {
                return None;
            }
            let mut val = PdhFmtCounterValue {
                cstatus: 0,
                _pad: 0,
                u: PdhFmtValueUnion { double_value: 0.0 },
            };
            if (self.get_val)(self.counter, PDH_FMT_DOUBLE, ptr::null_mut(), &mut val) != 0 {
                return None;
            }
            if val.cstatus <= 1 {
                let pct = val.u.double_value;
                if pct > 5.0 && pct < 400.0 {
                    return Some(pct);
                }
            }
            None
        }
    }
}

impl Drop for PdhPerfCounter {
    fn drop(&mut self) {
        if !self.query.is_null() {
            unsafe {
                let _ = (self.close)(self.query);
            }
        }
    }
}

/// Ultra-lightweight native Win32 CPU utilization & real effective clock sampler.
/// Reads exact Task-Manager-equivalent live turbo/idle frequency via persistent PDH counter.
pub struct CpuSampler {
    prev_idle: u64,
    prev_kernel: u64,
    prev_user: u64,
    num_cpus: usize,
    base_clock_mhz: i32,
    max_clock_mhz: i32,
    pdh_perf: Option<PdhPerfCounter>,
}

impl CpuSampler {
    pub fn new(wmi_max_mhz: Option<i32>) -> Self {
        let mut sys = SYSTEM_INFO::default();
        unsafe { GetSystemInfo(&mut sys) };
        let num_cpus = (sys.dwNumberOfProcessors as usize).clamp(1, 64);
        let base_clock_mhz = query_base_clock_mhz(num_cpus).unwrap_or(2200);

        let mut sampler = Self {
            prev_idle: 0,
            prev_kernel: 0,
            prev_user: 0,
            num_cpus,
            base_clock_mhz,
            max_clock_mhz: wmi_max_mhz.unwrap_or(5200).max(base_clock_mhz),
            pdh_perf: PdhPerfCounter::open(),
        };
        let _ = sampler.sample_usage();
        sampler
    }

    pub fn sample_usage(&mut self) -> i32 {
        let mut idle = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_err() } {
            return -1;
        }
        let i = ft_u64(idle);
        let k = ft_u64(kernel);
        let u = ft_u64(user);

        if self.prev_kernel == 0 && self.prev_user == 0 {
            self.prev_idle = i;
            self.prev_kernel = k;
            self.prev_user = u;
            return 0;
        }

        let di = i.saturating_sub(self.prev_idle);
        let dk = k.saturating_sub(self.prev_kernel);
        let du = u.saturating_sub(self.prev_user);

        self.prev_idle = i;
        self.prev_kernel = k;
        self.prev_user = u;

        let total = dk.saturating_add(du);
        if total == 0 {
            return 0;
        }
        let busy = total.saturating_sub(di);
        ((busy as f64 / total as f64) * 100.0).round().clamp(0.0, 100.0) as i32
    }

    pub fn sample_clock_mhz(&self) -> (i32, i32) {
        if let Some(pdh) = &self.pdh_perf {
            if let Some(pct) = pdh.sample_perf_pct() {
                let eff_mhz = ((self.base_clock_mhz as f64) * (pct / 100.0)).round() as i32;
                if eff_mhz > 200 {
                    return (eff_mhz, self.max_clock_mhz);
                }
            }
        }
        // Fallback to CallNtPowerInformation if PDH unavailable
        let cur = query_nt_current_mhz(self.num_cpus).unwrap_or(-1);
        (cur, self.max_clock_mhz)
    }
}

fn query_base_clock_mhz(num_cpus: usize) -> Option<i32> {
    let mut infos = vec![ProcessorPowerInformation::default(); num_cpus];
    let buf_bytes = (infos.len() * size_of::<ProcessorPowerInformation>()) as u32;
    let status = unsafe {
        CallNtPowerInformation(
            ProcessorInformation,
            None,
            0,
            Some(infos.as_mut_ptr() as *mut _),
            buf_bytes,
        )
    };
    if status.0 != 0 {
        return None;
    }
    let m = infos.iter().map(|i| i.max_mhz).max().unwrap_or(0) as i32;
    if m > 0 { Some(m) } else { None }
}

fn query_nt_current_mhz(num_cpus: usize) -> Option<i32> {
    let mut infos = vec![ProcessorPowerInformation::default(); num_cpus];
    let buf_bytes = (infos.len() * size_of::<ProcessorPowerInformation>()) as u32;
    let status = unsafe {
        CallNtPowerInformation(
            ProcessorInformation,
            None,
            0,
            Some(infos.as_mut_ptr() as *mut _),
            buf_bytes,
        )
    };
    if status.0 != 0 {
        return None;
    }
    let m = infos.iter().map(|i| i.current_mhz).max().unwrap_or(0) as i32;
    if m > 0 { Some(m) } else { None }
}

#[inline]
fn ft_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}
