use std::mem::size_of;
use windows::core::{BSTR, GUID, Interface, VARIANT};
use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree, VARIANT_BOOL};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Power::{
    PowerEnumerate, PowerGetActiveScheme, PowerReadFriendlyName, PowerSetActiveScheme,
    ACCESS_SCHEME,
};
use windows::Win32::System::TaskScheduler::{
    IExecAction, ITaskService, TaskScheduler, TASK_ACTION_EXEC, TASK_CREATE_OR_UPDATE,
    TASK_LOGON_INTERACTIVE_TOKEN, TASK_RUNLEVEL_HIGHEST, TASK_TRIGGER_LOGON,
};

const TASK_NAME: &str = "LegionKit_Autorun";
const VARIANT_TRUE: VARIANT_BOOL = VARIANT_BOOL(-1);
const VARIANT_FALSE: VARIANT_BOOL = VARIANT_BOOL(0);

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
    let guid =
        parse_guid(guid_str).ok_or_else(|| format!("无效的电源计划 GUID: {guid_str}"))?;
    let res = unsafe { PowerSetActiveScheme(None, Some(&guid)) };
    if res == ERROR_SUCCESS {
        Ok(())
    } else if res.0 == 5 {
        Err("切换电源计划失败：权限不足或受系统组策略限制".into())
    } else {
        Err(format!("切换电源计划失败 (错误码 {})", res.0))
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
        PowerReadFriendlyName(
            None,
            Some(guid),
            None,
            None,
            Some(buf.as_mut_ptr()),
            &mut size,
        )
    };
    if res != ERROR_SUCCESS || size < 2 {
        return None;
    }
    let words =
        unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u16, (size as usize) / 2) };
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

fn connect_task_service() -> Result<ITaskService, String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let svc: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| explain_task_err("创建计划任务服务失败", e))?;
        let empty = VARIANT::new();
        svc.Connect(&empty, &empty, &empty, &empty)
            .map_err(|e| explain_task_err("连接系统计划任务服务失败", e))?;
        Ok(svc)
    }
}

fn explain_task_err(prefix: &str, err: windows::core::Error) -> String {
    let code = err.code().0 as u32;
    match code {
        0x8007_0005 => format!("{prefix}：没有管理员权限，请右键以管理员身份运行"),
        0x8007_0422 => format!("{prefix}：系统 Task Scheduler 服务未启用"),
        0x8007_06BA => format!("{prefix}：RPC / 计划任务服务不可用"),
        _ => format!("{prefix} (0x{code:08X})"),
    }
}

/// Elevated autorun via native Windows Task Scheduler COM API (`ITaskService`).
/// Works reliably even when `schtasks.exe` is restricted or blocked, and runs on battery too.
pub fn is_autorun_enabled() -> bool {
    let Ok(svc) = connect_task_service() else {
        return false;
    };
    unsafe {
        let Ok(root) = svc.GetFolder(&BSTR::from("\\")) else {
            return false;
        };
        root.GetTask(&BSTR::from(TASK_NAME)).is_ok()
    }
}

pub fn set_autorun_enabled(enable: bool) -> Result<(), String> {
    let svc = connect_task_service()?;
    unsafe {
        let root = svc
            .GetFolder(&BSTR::from("\\"))
            .map_err(|e| explain_task_err("读取计划任务目录失败", e))?;

        if !enable {
            match root.DeleteTask(&BSTR::from(TASK_NAME), 0) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    let code = e.code().0 as u32;
                    // 0x80070002 = ERROR_FILE_NOT_FOUND (already deleted)
                    if code == 0x8007_0002 {
                        return Ok(());
                    }
                    return Err(explain_task_err("删除开机自启任务失败", e));
                }
            }
        }

        let exe = std::env::current_exe()
            .map_err(|e| format!("无法获取程序路径: {e}"))?;
        let exe_str = exe.to_string_lossy().to_string();
        let dir_str = exe
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();

        let def = svc
            .NewTask(0)
            .map_err(|e| explain_task_err("初始化计划任务定义失败", e))?;

        let principal = def
            .Principal()
            .map_err(|e| explain_task_err("获取任务权限对象失败", e))?;
        principal
            .SetRunLevel(TASK_RUNLEVEL_HIGHEST)
            .map_err(|e| explain_task_err("设置管理员权限失败", e))?;

        let settings = def
            .Settings()
            .map_err(|e| explain_task_err("获取任务配置失败", e))?;
        let _ = settings.SetDisallowStartIfOnBatteries(VARIANT_FALSE);
        let _ = settings.SetStopIfGoingOnBatteries(VARIANT_FALSE);
        let _ = settings.SetExecutionTimeLimit(&BSTR::from("PT0S"));
        let _ = settings.SetEnabled(VARIANT_TRUE);

        let triggers = def
            .Triggers()
            .map_err(|e| explain_task_err("获取触发器集合失败", e))?;
        let trig = triggers
            .Create(TASK_TRIGGER_LOGON)
            .map_err(|e| explain_task_err("创建登录触发器失败", e))?;
        let _ = trig.SetEnabled(VARIANT_TRUE);

        let actions = def
            .Actions()
            .map_err(|e| explain_task_err("获取动作集合失败", e))?;
        let action = actions
            .Create(TASK_ACTION_EXEC)
            .map_err(|e| explain_task_err("创建启动动作失败", e))?;
        let exec: IExecAction = action
            .cast()
            .map_err(|e| explain_task_err("转换启动动作接口失败", e))?;
        exec.SetPath(&BSTR::from(exe_str))
            .map_err(|e| explain_task_err("写入程序路径失败", e))?;
        exec.SetArguments(&BSTR::from("--minimized"))
            .map_err(|e| explain_task_err("写入启动参数失败", e))?;
        if !dir_str.is_empty() {
            let _ = exec.SetWorkingDirectory(&BSTR::from(dir_str));
        }

        let empty = VARIANT::new();
        root.RegisterTaskDefinition(
            &BSTR::from(TASK_NAME),
            &def,
            TASK_CREATE_OR_UPDATE.0,
            &empty,
            &empty,
            TASK_LOGON_INTERACTIVE_TOKEN,
            &empty,
        )
        .map_err(|e| explain_task_err("注册开机自启失败", e))?;

        Ok(())
    }
}
