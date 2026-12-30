use std::mem::size_of;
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

/// Ultra-lightweight native Win32 CPU utilization & clock sampler.
/// Uses `GetSystemTimes` + `CallNtPowerInformation` directly (zero PDH/WMI overhead).
pub struct CpuSampler {
    prev_idle: u64,
    prev_kernel: u64,
    prev_user: u64,
    num_cpus: usize,
    max_clock_mhz: i32,
}

impl CpuSampler {
    pub fn new(wmi_max_mhz: Option<i32>) -> Self {
        let mut sys = SYSTEM_INFO::default();
        unsafe { GetSystemInfo(&mut sys) };
        let num_cpus = (sys.dwNumberOfProcessors as usize).clamp(1, 64);

        let mut sampler = Self {
            prev_idle: 0,
            prev_kernel: 0,
            prev_user: 0,
            num_cpus,
            max_clock_mhz: wmi_max_mhz.unwrap_or(5200),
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
        let mut infos = vec![ProcessorPowerInformation::default(); self.num_cpus];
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
            return (-1, self.max_clock_mhz);
        }
        let cur = infos.iter().map(|i| i.current_mhz).max().unwrap_or(0) as i32;
        let base_max = infos.iter().map(|i| i.max_mhz).max().unwrap_or(0) as i32;
        let max_mhz = self.max_clock_mhz.max(base_max);
        (if cur > 0 { cur } else { -1 }, max_mhz)
    }
}

#[inline]
fn ft_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}
