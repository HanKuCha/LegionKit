use serde::{Deserialize, Serialize};
use std::mem::size_of;
use std::ptr;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_READ_DATA, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FILE_WRITE_DATA, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Registry::{
    RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE,
    REG_SZ,
};

const IOCTL_ENERGY_BATTERY_INFORMATION: u32 = 0x8310_2138;
const IOCTL_ENERGY_SETTINGS: u32 = 0x8310_20E8;
const IOCTL_ENERGY_BATTERY_CHARGE_MODE: u32 = 0x8310_20F8;
const IOCTL_ENERGY_KEYBOARD: u32 = 0x8310_2144;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BatteryMode {
    Conservation,
    Normal,
    RapidCharge,
}

impl BatteryMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Conservation => "养护模式",
            Self::Normal => "常规充电",
            Self::RapidCharge => "快速充电",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlwaysOnUsbMode {
    Off,
    OnWhenSleeping,
    OnAlways,
}

impl AlwaysOnUsbMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "关闭",
            Self::OnWhenSleeping => "仅插电休眠供电",
            Self::OnAlways => "始终供电",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WhiteKbBacklight {
    Off,
    Low,
    High,
}

impl WhiteKbBacklight {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "关闭",
            Self::Low => "低亮",
            Self::High => "高亮",
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LenovoBatteryRawInfo {
    _bytes1: [u8; 13],
    pub temperature: u16,
    pub manufacture_date: u16,
    pub first_use_date: u16,
    _bytes2: [u8; 64],
}

#[derive(Debug, Clone, Default)]
pub struct LenovoBatteryExtra {
    pub temperature_c: Option<f32>,
    pub manufacture_date: Option<String>,
    pub first_use_date: Option<String>,
}

/// Safe wrapper over Lenovo's `\\.\EnergyDrv` ACPI Virtual Power Controller (`ACPI\VPC2004`).
pub struct EnergyDriver {
    handle: HANDLE,
}

unsafe impl Send for EnergyDriver {}

impl EnergyDriver {
    pub fn open() -> Result<Self, String> {
        let path: Vec<u16> = "\\\\.\\EnergyDrv\0".encode_utf16().collect();
        let handle = unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                (FILE_READ_DATA | FILE_WRITE_DATA).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
            .map_err(|e| format!("Failed to open \\\\.\\EnergyDrv: {e}"))?
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_invalid() {
            return Err("Invalid \\\\.\\EnergyDrv handle".into());
        }
        Ok(Self { handle })
    }

    fn ioctl_u32(&self, code: u32, in_val: u32) -> Result<u32, String> {
        let mut out_val: u32 = 0;
        let mut returned: u32 = 0;
        unsafe {
            DeviceIoControl(
                self.handle,
                code,
                Some(&in_val as *const u32 as *const _),
                size_of::<u32>() as u32,
                Some(&mut out_val as *mut u32 as *mut _),
                size_of::<u32>() as u32,
                Some(&mut returned),
                None,
            )
            .map_err(|e| format!("DeviceIoControl(0x{code:08X}) failed: {e}"))?;
        }
        Ok(out_val)
    }

    // --- Battery Charge Mode ---

    pub fn get_battery_mode(&self) -> Result<BatteryMode, String> {
        let raw = self.ioctl_u32(IOCTL_ENERGY_BATTERY_CHARGE_MODE, 0xFF)?;
        let rev = raw.swap_bytes();
        if get_bit(rev, 17) {
            Ok(if get_bit(rev, 26) {
                BatteryMode::RapidCharge
            } else {
                BatteryMode::Normal
            })
        } else if get_bit(rev, 29) {
            Ok(BatteryMode::Conservation)
        } else {
            Ok(BatteryMode::Normal)
        }
    }

    pub fn set_battery_mode(&self, mode: BatteryMode) -> Result<(), String> {
        let prev = self.get_battery_mode().unwrap_or(BatteryMode::Normal);
        let codes: &[u32] = match mode {
            BatteryMode::Conservation => {
                if prev == BatteryMode::RapidCharge {
                    &[0x8, 0x3]
                } else {
                    &[0x3]
                }
            }
            BatteryMode::Normal => {
                if prev == BatteryMode::Conservation {
                    &[0x5]
                } else {
                    &[0x8]
                }
            }
            BatteryMode::RapidCharge => {
                if prev == BatteryMode::Conservation {
                    &[0x5, 0x7]
                } else {
                    &[0x7]
                }
            }
        };
        for &c in codes {
            self.ioctl_u32(IOCTL_ENERGY_BATTERY_CHARGE_MODE, c)?;
        }
        sync_vantage_battery_registry(mode);
        Ok(())
    }

    // --- Always-On USB ---

    pub fn get_always_on_usb(&self) -> Result<AlwaysOnUsbMode, String> {
        let raw = self.ioctl_u32(IOCTL_ENERGY_SETTINGS, 0x2)?;
        let rev = raw.swap_bytes();
        if get_bit(rev, 31) {
            if get_bit(rev, 23) {
                Ok(AlwaysOnUsbMode::OnAlways)
            } else {
                Ok(AlwaysOnUsbMode::OnWhenSleeping)
            }
        } else {
            Ok(AlwaysOnUsbMode::Off)
        }
    }

    pub fn set_always_on_usb(&self, mode: AlwaysOnUsbMode) -> Result<(), String> {
        let codes: &[u32] = match mode {
            AlwaysOnUsbMode::Off => &[0xB, 0x12],
            AlwaysOnUsbMode::OnWhenSleeping => &[0xA, 0x12],
            AlwaysOnUsbMode::OnAlways => &[0xA, 0x13],
        };
        for &c in codes {
            self.ioctl_u32(IOCTL_ENERGY_SETTINGS, c)?;
        }
        Ok(())
    }

    // --- Fn Lock ---

    pub fn get_fn_lock(&self) -> Result<bool, String> {
        let raw = self.ioctl_u32(IOCTL_ENERGY_SETTINGS, 0x2)?;
        Ok(get_bit(raw, 10))
    }

    pub fn set_fn_lock(&self, locked: bool) -> Result<(), String> {
        let code = if locked { 0xE } else { 0xF };
        self.ioctl_u32(IOCTL_ENERGY_SETTINGS, code)?;
        Ok(())
    }

    // --- White Keyboard Backlight (driver fallback) ---

    pub fn supports_driver_white_kb(&self) -> bool {
        self.ioctl_u32(IOCTL_ENERGY_KEYBOARD, 0x1)
            .map(|v| (v >> 1) == 0x2)
            .unwrap_or(false)
    }

    pub fn get_driver_white_kb(&self) -> Result<WhiteKbBacklight, String> {
        let raw = self.ioctl_u32(IOCTL_ENERGY_KEYBOARD, 0x22)?;
        match raw {
            0x1 => Ok(WhiteKbBacklight::Off),
            0x3 => Ok(WhiteKbBacklight::Low),
            0x5 => Ok(WhiteKbBacklight::High),
            _ => Err(format!("Unknown driver KB backlight state: 0x{raw:X}")),
        }
    }

    pub fn set_driver_white_kb(&self, state: WhiteKbBacklight) -> Result<(), String> {
        let code = match state {
            WhiteKbBacklight::Off => 0x00023,
            WhiteKbBacklight::Low => 0x10023,
            WhiteKbBacklight::High => 0x20023,
        };
        self.ioctl_u32(IOCTL_ENERGY_KEYBOARD, code)?;
        Ok(())
    }

    // --- Lenovo Battery Extra Info (Temperature + Dates) ---

    pub fn get_lenovo_battery_extra(&self) -> LenovoBatteryExtra {
        for idx in 0u32..3 {
            let mut info: LenovoBatteryRawInfo = unsafe { std::mem::zeroed() };
            let mut returned: u32 = 0;
            let ok = unsafe {
                DeviceIoControl(
                    self.handle,
                    IOCTL_ENERGY_BATTERY_INFORMATION,
                    Some(&idx as *const u32 as *const _),
                    size_of::<u32>() as u32,
                    Some(&mut info as *mut LenovoBatteryRawInfo as *mut _),
                    size_of::<LenovoBatteryRawInfo>() as u32,
                    Some(&mut returned),
                    None,
                )
                .is_ok()
            };
            if !ok {
                continue;
            }
            if info.temperature == 0 || info.temperature == u16::MAX {
                continue;
            }
            let temp_c = (info.temperature as f64 - 2731.6) / 10.0;
            return LenovoBatteryExtra {
                temperature_c: if temp_c > 0.0 && temp_c < 100.0 {
                    Some(temp_c as f32)
                } else {
                    None
                },
                manufacture_date: decode_lenovo_date(info.manufacture_date),
                first_use_date: decode_lenovo_date(info.first_use_date),
            };
        }
        LenovoBatteryExtra::default()
    }
}

impl Drop for EnergyDriver {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

#[inline]
fn get_bit(val: u32, n: u32) -> bool {
    (val & (1u32 << n)) != 0
}

fn decode_lenovo_date(raw: u16) -> Option<String> {
    if raw == 0 {
        return None;
    }
    let year = (raw >> 9) as u32 + 1980;
    let month = ((raw >> 5) & 0xF) as u32;
    let day = (raw & 0x1F) as u32;
    if (2018..=2035).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day) {
        Some(format!("{year:04}-{month:02}-{day:02}"))
    } else {
        None
    }
}

fn sync_vantage_battery_registry(mode: BatteryMode) {
    let val = match mode {
        BatteryMode::Normal => "Normal",
        BatteryMode::RapidCharge => "Quick",
        BatteryMode::Conservation => "Storage",
    };
    let subkey: Vec<u16> = "Software\\Lenovo\\VantageService\\AddinData\\IdeaNotebookAddin\0"
        .encode_utf16()
        .collect();
    let name: Vec<u16> = "BatteryChargeMode\0".encode_utf16().collect();
    let data_w: Vec<u16> = format!("{val}\0").encode_utf16().collect();
    let data_bytes = unsafe {
        std::slice::from_raw_parts(data_w.as_ptr() as *const u8, data_w.len() * 2)
    };
    unsafe {
        let mut hkey = HKEY(ptr::null_mut());
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .is_ok()
        {
            let _ = RegSetValueExW(hkey, PCWSTR(name.as_ptr()), 0, REG_SZ, Some(data_bytes));
            let _ = windows::Win32::System::Registry::RegCloseKey(hkey);
        }
    }
}
