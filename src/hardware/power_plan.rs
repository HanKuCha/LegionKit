use std::mem::size_of;
use std::os::windows::process::CommandExt;
use std::process::Command;
use windows::core::GUID;
use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree};
use windows::Win32::System::Power::{
    PowerEnumerate, PowerGetActiveScheme, PowerReadFriendlyName, PowerSetActiveScheme,
    ACCESS_SCHEME,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const TASK_NAME: &str = "LegionKit_Autorun";

#[derive(Debug, Clone)]
pub struct WindowsPowerPlan {
    pub guid: String,
    pub name: String,
    pub is_active: bool,
}

pub fn list_power_plans() -> Vec<WindowsPowerPlan> {
    let active_guid = get_active_power_plan_guid();
    let mut plans = Vec::new();
    let mut index = 0u32;

    loop {
        let mut guid = GUID::zeroed();
        let mut size = size_of::<GUID>() as u32;
        let res = unsafe {
            PowerEnumerate(
                None,
                None,
                None,
                ACCESS_SCHEME,
                index,
                Some(&mut guid as *mut GUID as *mut u8),
                &mut size,
            )
        };
        if res != ERROR_SUCCESS {
            break;
        }
        let guid_str = format_guid(&guid);
        let name = read_plan_name(&guid).unwrap_or_else(|| guid_str.clone());
        let is_active = active_guid
            .as_ref()
            .map(|a| a.eq_ignore_ascii_case(&guid_str))
            .unwrap_or(false);
        plans.push(WindowsPowerPlan {
            guid: guid_str,
            name,
            is_active,
        });
        index += 1;
    }
    plans
}

pub fn set_active_power_plan(guid_str: &str) -> Result<(), String> {
    let guid = parse_guid(guid_str).ok_or_else(|| format!("Invalid power plan GUID: {guid_str}"))?;
    let res = unsafe { PowerSetActiveScheme(None, Some(&guid)) };
    if res == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("PowerSetActiveScheme failed: {:?}", res))
    }
}

fn get_active_power_plan_guid() -> Option<String> {
    unsafe {
        let mut ptr: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut ptr) == ERROR_SUCCESS && !ptr.is_null() {
            let s = format_guid(&*ptr);
            let _ = LocalFree(HLOCAL(ptr as *mut _));
            Some(s)
        } else {
            None
        }
    }
}

fn read_plan_name(guid: &GUID) -> Option<String> {
    let mut size = 512u32;
    let mut buf = vec![0u8; size as usize];
    let res = unsafe {
        PowerReadFriendlyName(None, Some(guid), None, None, Some(buf.as_mut_ptr()), &mut size)
    };
    if res != ERROR_SUCCESS || size < 2 {
        return None;
    }
    let words = unsafe {
        std::slice::from_raw_parts(buf.as_ptr() as *const u16, (size as usize) / 2)
    };
    let end = words.iter().position(|&c| c == 0).unwrap_or(words.len());
    Some(String::from_utf16_lossy(&words[..end]))
}

fn format_guid(g: &GUID) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        g.data1,
        g.data2,
        g.data3,
        g.data4[0],
        g.data4[1],
        g.data4[2],
        g.data4[3],
        g.data4[4],
        g.data4[5],
        g.data4[6],
        g.data4[7],
    )
}

fn parse_guid(s: &str) -> Option<GUID> {
    let clean = s.trim().trim_matches(|c| c == '{' || c == '}');
    let parts: Vec<&str> = clean.split('-').collect();
    if parts.len() != 5 {
        return None;
    }
    let d1 = u32::from_str_radix(parts[0], 16).ok()?;
    let d2 = u16::from_str_radix(parts[1], 16).ok()?;
    let d3 = u16::from_str_radix(parts[2], 16).ok()?;
    let p3 = u16::from_str_radix(parts[3], 16).ok()?;
    let p4 = u64::from_str_radix(parts[4], 16).ok()?;
    let d4 = [
        (p3 >> 8) as u8,
        (p3 & 0xFF) as u8,
        ((p4 >> 40) & 0xFF) as u8,
        ((p4 >> 32) & 0xFF) as u8,
        ((p4 >> 24) & 0xFF) as u8,
        ((p4 >> 16) & 0xFF) as u8,
        ((p4 >> 8) & 0xFF) as u8,
        (p4 & 0xFF) as u8,
    ];
    Some(GUID {
        data1: d1,
        data2: d2,
        data3: d3,
        data4: d4,
    })
}

/// Elevated autorun via Windows Task Scheduler (so UAC never blocks startup at logon!).
pub fn is_autorun_enabled() -> bool {
    Command::new("schtasks")
        .args(["/Query", "/TN", TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn set_autorun_enabled(enable: bool) -> Result<(), String> {
    if enable {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let tr = format!("\"{}\" --minimized", exe.display());
        let out = Command::new("schtasks")
            .args([
                "/Create",
                "/F",
                "/TN",
                TASK_NAME,
                "/SC",
                "ONLOGON",
                "/RL",
                "HIGHEST",
                "/TR",
                &tr,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).to_string())
        }
    } else {
        let _ = Command::new("schtasks")
            .args(["/Delete", "/F", "/TN", TASK_NAME])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        Ok(())
    }
}
