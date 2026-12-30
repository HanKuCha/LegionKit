use crate::hardware::energy_drv::EnergyDriver;
use std::mem::size_of;
use windows::core::{GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_READ_DATA, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FILE_WRITE_DATA, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Power::{
    BatteryInformation, GetSystemPowerStatus, BATTERY_INFORMATION, BATTERY_QUERY_INFORMATION,
    BATTERY_STATUS, BATTERY_WAIT_STATUS, IOCTL_BATTERY_QUERY_INFORMATION,
    IOCTL_BATTERY_QUERY_STATUS, IOCTL_BATTERY_QUERY_TAG, SYSTEM_POWER_STATUS,
};

// GUID_DEVCLASS_BATTERY = {72631e54-78a4-11d0-bcf7-00aa00b7b32a}
const GUID_DEVCLASS_BATTERY: GUID = GUID::from_u128(0x72631e54_78a4_11d0_bcf7_00aa00b7b32a);

#[derive(Debug, Clone, Default)]
pub struct BatterySnapshot {
    pub present: bool,
    pub ac_online: bool,
    pub percent: u8,
    pub remaining_seconds: i32,
    pub rate_mw: i32,
    pub capacity_mwh: u32,
    pub full_charge_mwh: u32,
    pub design_capacity_mwh: u32,
    pub cycle_count: u32,
    pub voltage_mv: u32,
    pub temperature_c: Option<f32>,
    pub manufacture_date: Option<String>,
    pub first_use_date: Option<String>,
}

impl BatterySnapshot {
    pub fn health_percent(&self) -> f32 {
        if self.design_capacity_mwh > 0 {
            ((self.full_charge_mwh as f64 / self.design_capacity_mwh as f64) * 100.0) as f32
        } else {
            0.0
        }
    }

    pub fn rate_watts(&self) -> f32 {
        self.rate_mw as f32 / 1000.0
    }
}

pub fn is_ac_online() -> bool {
    let mut sps = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut sps).is_ok() } {
        sps.ACLineStatus == 1
    } else {
        true
    }
}

pub struct BatteryReader {
    handle: Option<HANDLE>,
}

unsafe impl Send for BatteryReader {}

impl BatteryReader {
    pub fn new() -> Self {
        Self {
            handle: open_battery_device().ok(),
        }
    }

    pub fn read(&mut self, energy: Option<&EnergyDriver>) -> BatterySnapshot {
        let mut snap = BatterySnapshot::default();
        let mut sps = SYSTEM_POWER_STATUS::default();
        if unsafe { GetSystemPowerStatus(&mut sps).is_ok() } {
            snap.ac_online = sps.ACLineStatus == 1;
            snap.percent = if sps.BatteryLifePercent <= 100 {
                sps.BatteryLifePercent
            } else {
                0
            };
            snap.remaining_seconds = sps.BatteryLifeTime as i32;
            snap.present = (sps.BatteryFlag & 128) == 0;
        }

        if self.handle.is_none() {
            self.handle = open_battery_device().ok();
        }

        if let Some(h) = self.handle {
            if let Ok((bi, bs)) = query_battery_ioctl(h) {
                snap.present = true;
                snap.design_capacity_mwh = bi.DesignedCapacity;
                snap.full_charge_mwh = bi.FullChargedCapacity;
                snap.cycle_count = bi.CycleCount;
                snap.capacity_mwh = bs.Capacity;
                snap.voltage_mv = bs.Voltage;
                snap.rate_mw = if bs.Rate == i32::MIN { 0 } else { bs.Rate };
            }
        }

        if let Some(drv) = energy {
            let extra = drv.get_lenovo_battery_extra();
            snap.temperature_c = extra.temperature_c;
            snap.manufacture_date = extra.manufacture_date;
            snap.first_use_date = extra.first_use_date;
        }

        snap
    }
}

impl Drop for BatteryReader {
    fn drop(&mut self) {
        if let Some(h) = self.handle.take() {
            if !h.is_invalid() {
                unsafe {
                    let _ = CloseHandle(h);
                }
            }
        }
    }
}

fn open_battery_device() -> Result<HANDLE, String> {
    unsafe {
        let dev_info = SetupDiGetClassDevsW(
            Some(&GUID_DEVCLASS_BATTERY),
            None,
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
        .map_err(|e| format!("SetupDiGetClassDevsW: {e}"))?;

        let mut iface = SP_DEVICE_INTERFACE_DATA {
            cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };

        if SetupDiEnumDeviceInterfaces(dev_info, None, &GUID_DEVCLASS_BATTERY, 0, &mut iface)
            .is_err()
        {
            let _ = SetupDiDestroyDeviceInfoList(dev_info);
            return Err("No battery interface".into());
        }

        let mut req_size = 0u32;
        let _ = SetupDiGetDeviceInterfaceDetailW(
            dev_info,
            &iface,
            None,
            0,
            Some(&mut req_size),
            None,
        );
        if req_size == 0 {
            let _ = SetupDiDestroyDeviceInfoList(dev_info);
            return Err("Empty battery detail size".into());
        }

        let mut buf = vec![0u8; req_size as usize];
        let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
        (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;

        let ok = SetupDiGetDeviceInterfaceDetailW(
            dev_info,
            &iface,
            Some(detail),
            req_size,
            None,
            None,
        );
        let _ = SetupDiDestroyDeviceInfoList(dev_info);
        ok.map_err(|e| format!("SetupDiGetDeviceInterfaceDetailW: {e}"))?;

        let path_ptr = std::ptr::addr_of!((*detail).DevicePath) as *const u16;
        let handle = CreateFileW(
            PCWSTR(path_ptr),
            (FILE_READ_DATA | FILE_WRITE_DATA).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .map_err(|e| format!("CreateFileW battery: {e}"))?;

        if handle == INVALID_HANDLE_VALUE || handle.is_invalid() {
            return Err("Invalid battery handle".into());
        }
        Ok(handle)
    }
}

fn query_battery_ioctl(handle: HANDLE) -> Result<(BATTERY_INFORMATION, BATTERY_STATUS), String> {
    unsafe {
        let wait_ms: u32 = 0;
        let mut tag: u32 = 0;
        let mut ret: u32 = 0;
        DeviceIoControl(
            handle,
            IOCTL_BATTERY_QUERY_TAG,
            Some(&wait_ms as *const u32 as *const _),
            size_of::<u32>() as u32,
            Some(&mut tag as *mut u32 as *mut _),
            size_of::<u32>() as u32,
            Some(&mut ret),
            None,
        )
        .map_err(|e| format!("IOCTL_BATTERY_QUERY_TAG: {e}"))?;

        let q = BATTERY_QUERY_INFORMATION {
            BatteryTag: tag,
            InformationLevel: BatteryInformation,
            AtRate: 0,
        };
        let mut bi = BATTERY_INFORMATION::default();
        DeviceIoControl(
            handle,
            IOCTL_BATTERY_QUERY_INFORMATION,
            Some(&q as *const _ as *const _),
            size_of::<BATTERY_QUERY_INFORMATION>() as u32,
            Some(&mut bi as *mut _ as *mut _),
            size_of::<BATTERY_INFORMATION>() as u32,
            Some(&mut ret),
            None,
        )
        .map_err(|e| format!("IOCTL_BATTERY_QUERY_INFORMATION: {e}"))?;

        let ws = BATTERY_WAIT_STATUS {
            BatteryTag: tag,
            Timeout: 0,
            PowerState: 0,
            LowCapacity: 0,
            HighCapacity: 0,
        };
        let mut bs = BATTERY_STATUS::default();
        DeviceIoControl(
            handle,
            IOCTL_BATTERY_QUERY_STATUS,
            Some(&ws as *const _ as *const _),
            size_of::<BATTERY_WAIT_STATUS>() as u32,
            Some(&mut bs as *mut _ as *mut _),
            size_of::<BATTERY_STATUS>() as u32,
            Some(&mut ret),
            None,
        )
        .map_err(|e| format!("IOCTL_BATTERY_QUERY_STATUS: {e}"))?;

        Ok((bi, bs))
    }
}
