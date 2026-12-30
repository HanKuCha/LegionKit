#![allow(non_snake_case)]

use std::collections::HashMap;
use std::ptr;
use windows::core::{BSTR, PCWSTR, PWSTR, VARIANT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoInitializeSecurity, CoSetProxyBlanket,
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayCreateVector, SafeArrayDestroy, SafeArrayGetElement,
    SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData,
};
use windows::Win32::System::Variant::{
    VT_ARRAY, VT_BOOL, VT_BSTR, VT_I2, VT_I4, VT_UI1, VT_UI2, VT_UI4,
};
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE,
};

const RPC_C_AUTHN_WINNT: u32 = 10;
const RPC_C_AUTHZ_NONE: u32 = 0;

/// Capability IDs from Lenovo Gen 8/9 WMI (`LENOVO_OTHER_METHOD` / `LENOVO_CAPABILITY_DATA_*`)
#[allow(dead_code)]
pub mod cap_id {
    pub const IGPU_MODE: u32 = 0x0001_0000;
    pub const FLIP_TO_START: u32 = 0x0003_0000;
    pub const NVIDIA_DDS: u32 = 0x0004_0000;
    pub const SUPPORTED_POWER_MODES: u32 = 0x0007_0000;
    pub const LEGION_ZONE_VERSION: u32 = 0x0009_0000;
    pub const IGPU_MODE_CHANGE_STATUS: u32 = 0x000F_0000;
    pub const GODMODE_FNQ_SWITCHABLE: u32 = 0x0010_0000;
    pub const OVERDRIVE: u32 = 0x001A_0000;

    // GodMode / Custom Mode adjustable capabilities (FF = Custom mode mask; masked with 0xFFFF00FF when calling Get/SetFeatureValue)
    pub const CPU_SHORT_TERM_POWER_LIMIT: u32 = 0x0101_FF00;
    pub const CPU_LONG_TERM_POWER_LIMIT: u32 = 0x0102_FF00;
    pub const CPU_PEAK_POWER_LIMIT: u32 = 0x0103_FF00;
    pub const CPU_TEMP_LIMIT: u32 = 0x0104_FF00;
    pub const APU_SPPT_POWER_LIMIT: u32 = 0x0105_FF00;
    pub const CPU_CROSS_LOADING_POWER_LIMIT: u32 = 0x0106_FF00;
    pub const CPU_PL1_TAU: u32 = 0x0107_FF00;

    pub const GPU_POWER_BOOST: u32 = 0x0201_FF00;
    pub const GPU_CONFIGURABLE_TGP: u32 = 0x0202_FF00;
    pub const GPU_TEMP_LIMIT: u32 = 0x0203_FF00;
    pub const GPU_TOTAL_POWER_OFFSET: u32 = 0x0204_FF00;
    pub const GPU_TO_CPU_DYNAMIC_BOOST: u32 = 0x020B_FF00;

    pub const GPU_STATUS: u32 = 0x0207_0000;
    pub const INSTANT_BOOT_AC: u32 = 0x0301_0001;
    pub const INSTANT_BOOT_USB_PD: u32 = 0x0301_0002;

    pub const FAN_FULL_SPEED: u32 = 0x0402_0000;
    pub const CPU_CURRENT_FAN_SPEED: u32 = 0x0403_0001;
    pub const GPU_CURRENT_FAN_SPEED: u32 = 0x0403_0002;
    pub const CPU_CURRENT_TEMP: u32 = 0x0504_0000;
    pub const GPU_CURRENT_TEMP: u32 = 0x0505_0000;
}

#[derive(Debug, Clone)]
pub struct RangeCapability {
    pub id: u32,
    pub default_value: i32,
    pub min: i32,
    pub max: i32,
    pub step: i32,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct FanTableRow {
    pub fan_id: u8,
    pub sensor_id: u8,
    pub mode: u32,
    pub min_speed: u32,
    pub max_speed: u32,
    pub fan_speeds: Vec<u16>,
    pub sensor_temps: Vec<u16>,
}

#[derive(Debug, Clone, Default)]
pub struct MachineInfo {
    pub manufacturer: String,
    pub model: String,
    pub system_family: String,
    pub bios_version: String,
    pub cpu_name: String,
    pub gpu_name: String,
    pub ram_gb: u32,
    pub smart_fan_version: i32,
}

struct CachedClass {
    relpath: BSTR,
    class_obj: IWbemClassObject,
}

/// High-performance persistent WMI client bound to a single dedicated worker thread.
/// Connects once to `ROOT\WMI`, caches instance `__RELPATH` and class objects so every
/// method call executes directly via `IWbemServices::ExecMethod` in <0.3ms.
pub struct WmiClient {
    wmi: IWbemServices,
    cimv2: Option<IWbemServices>,
    classes: HashMap<&'static str, CachedClass>,
}

impl WmiClient {
    pub fn connect() -> Result<Self, String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = CoInitializeSecurity(
                None,
                -1,
                None,
                None,
                RPC_C_AUTHN_LEVEL_DEFAULT,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
                None,
            );

            let locator: IWbemLocator =
                CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| format!("CoCreateInstance WbemLocator failed: {e}"))?;

            let wmi = connect_namespace(&locator, "ROOT\\WMI")?;
            let cimv2 = connect_namespace(&locator, "ROOT\\CIMV2").ok();

            let mut client = Self {
                wmi,
                cimv2,
                classes: HashMap::new(),
            };

            for name in [
                "LENOVO_GAMEZONE_DATA",
                "LENOVO_OTHER_METHOD",
                "LENOVO_FAN_METHOD",
                "LENOVO_LIGHTING_METHOD",
            ] {
                let _ = client.cache_class(name);
            }

            Ok(client)
        }
    }

    fn cache_class(&mut self, class_name: &'static str) -> Result<(), String> {
        unsafe {
            let query = BSTR::from(format!("SELECT __RELPATH FROM {class_name}"));
            let wql = BSTR::from("WQL");
            let enumerator = self
                .wmi
                .ExecQuery(
                    &wql,
                    &query,
                    WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                    None,
                )
                .map_err(|e| format!("ExecQuery {class_name}: {e}"))?;

            let mut objs = [None];
            let mut returned = 0u32;
            let _ = enumerator.Next(WBEM_INFINITE, &mut objs, &mut returned);
            let Some(inst) = objs[0].take() else {
                return Err(format!("No instance for {class_name}"));
            };

            let relpath_str = get_prop_string(&inst, "__RELPATH")
                .ok_or_else(|| format!("Missing __RELPATH for {class_name}"))?;

            let mut class_obj: Option<IWbemClassObject> = None;
            let cls_bstr = BSTR::from(class_name);
            self.wmi
                .GetObject(&cls_bstr, Default::default(), None, Some(&mut class_obj), None)
                .map_err(|e| format!("GetObject {class_name}: {e}"))?;

            if let Some(class_obj) = class_obj {
                self.classes.insert(
                    class_name,
                    CachedClass {
                        relpath: BSTR::from(relpath_str),
                        class_obj,
                    },
                );
                Ok(())
            } else {
                Err(format!("Null class_obj for {class_name}"))
            }
        }
    }

    pub fn has_class(&self, class_name: &str) -> bool {
        self.classes.contains_key(class_name)
    }

    fn exec_method(
        &self,
        class_name: &str,
        method_name: &str,
        in_params: &[(&str, WmiArg)],
    ) -> Result<Option<IWbemClassObject>, String> {
        let cached = self
            .classes
            .get(class_name)
            .ok_or_else(|| format!("WMI class {class_name} not available"))?;

        unsafe {
            let method_w = to_wide(method_name);
            let in_instance = if in_params.is_empty() {
                None
            } else {
                let mut in_sig: Option<IWbemClassObject> = None;
                cached
                    .class_obj
                    .GetMethod(PCWSTR(method_w.as_ptr()), 0, &mut in_sig, ptr::null_mut())
                    .map_err(|e| format!("GetMethod {class_name}.{method_name}: {e}"))?;

                if let Some(sig) = in_sig {
                    let inst = sig
                        .SpawnInstance(0)
                        .map_err(|e| format!("SpawnInstance {method_name}: {e}"))?;
                    for (param_name, arg) in in_params {
                        let pname = to_wide(param_name);
                        let v = arg.to_variant()?;
                        inst.Put(PCWSTR(pname.as_ptr()), 0, &v, 0).map_err(|e| {
                            format!("Put {class_name}.{method_name}({param_name}): {e}")
                        })?;
                    }
                    Some(inst)
                } else {
                    None
                }
            };

            let mut out_params: Option<IWbemClassObject> = None;
            let method_bstr = BSTR::from(method_name);
            self.wmi
                .ExecMethod(
                    &cached.relpath,
                    &method_bstr,
                    Default::default(),
                    None,
                    in_instance.as_ref(),
                    Some(&mut out_params),
                    None,
                )
                .map_err(|e| format!("ExecMethod {class_name}.{method_name}: {e}"))?;

            Ok(out_params)
        }
    }

    // --- LENOVO_GAMEZONE_DATA ---

    pub fn gamezone_get_i32(&self, method: &str) -> Result<i32, String> {
        let out = self
            .exec_method("LENOVO_GAMEZONE_DATA", method, &[])?
            .ok_or_else(|| format!("No out params from {method}"))?;
        get_prop_i64(&out, "Data")
            .map(|v| v as i32)
            .ok_or_else(|| format!("Missing Data in {method}"))
    }

    pub fn gamezone_set_u32(&self, method: &str, param: &str, val: u32) -> Result<(), String> {
        let _ = self.exec_method("LENOVO_GAMEZONE_DATA", method, &[(param, WmiArg::U32(val))])?;
        Ok(())
    }

    pub fn get_smart_fan_mode(&self) -> Result<i32, String> {
        self.gamezone_get_i32("GetSmartFanMode")
    }

    pub fn set_smart_fan_mode(&self, raw_mode: u32) -> Result<(), String> {
        self.gamezone_set_u32("SetSmartFanMode", "Data", raw_mode)
    }

    pub fn get_intelligent_sub_mode(&self) -> Result<i32, String> {
        self.gamezone_get_i32("GetIntelligentSubMode")
    }

    pub fn set_intelligent_sub_mode(&self, val: u32) -> Result<(), String> {
        self.gamezone_set_u32("SetIntelligentSubMode", "Data", val)
    }

    pub fn get_gsync_status(&self) -> Result<i32, String> {
        self.gamezone_get_i32("GetGSyncStatus")
    }

    pub fn set_gsync_status(&self, val: u32) -> Result<(), String> {
        self.gamezone_set_u32("SetGSyncStatus", "Data", val)
    }

    pub fn is_support_gsync(&self) -> bool {
        self.gamezone_get_i32("IsSupportGSync").unwrap_or(0) > 0
    }

    pub fn is_support_igpu_mode(&self) -> bool {
        self.gamezone_get_i32("IsSupportIGPUMode").unwrap_or(0) > 0
    }

    pub fn get_tp_status(&self) -> Result<bool, String> {
        Ok(self.gamezone_get_i32("GetTPStatus")? != 0)
    }

    pub fn set_tp_status(&self, locked: bool) -> Result<(), String> {
        self.gamezone_set_u32("SetTPStatus", "Data", if locked { 1 } else { 0 })
    }

    pub fn get_winkey_status(&self) -> Result<bool, String> {
        Ok(self.gamezone_get_i32("GetWinKeyStatus")? != 0)
    }

    pub fn set_winkey_status(&self, disabled: bool) -> Result<(), String> {
        self.gamezone_set_u32("SetWinKeyStatus", "Data", if disabled { 1 } else { 0 })
    }

    pub fn get_od_status_gz(&self) -> Result<bool, String> {
        Ok(self.gamezone_get_i32("GetODStatus")? != 0)
    }

    pub fn set_od_status_gz(&self, enabled: bool) -> Result<(), String> {
        self.gamezone_set_u32("SetODStatus", "Data", if enabled { 1 } else { 0 })
    }

    #[allow(dead_code)]
    pub fn is_ac_fit_for_oc(&self) -> Option<bool> {
        self.gamezone_get_i32("IsACFitForOC").ok().map(|v| v == 1)
    }

    #[allow(dead_code)]
    pub fn get_power_charge_mode(&self) -> Option<i32> {
        self.gamezone_get_i32("GetPowerChargeMode").ok()
    }

    pub fn get_cpu_max_frequency_mhz(&self) -> Option<i32> {
        let v = self.gamezone_get_i32("GetCPUFrequency").ok()?;
        let low = v & 0xFFFF;
        let high = (v >> 16) & 0xFFFF;
        let m = low.max(high);
        if m > 0 { Some(m) } else { None }
    }

    // --- LENOVO_OTHER_METHOD ---

    pub fn get_feature_value(&self, id: u32) -> Result<i32, String> {
        let out = self
            .exec_method(
                "LENOVO_OTHER_METHOD",
                "GetFeatureValue",
                &[("IDs", WmiArg::U32(id))],
            )?
            .ok_or_else(|| "No out params from GetFeatureValue".to_string())?;
        get_prop_i64(&out, "value")
            .or_else(|| get_prop_i64(&out, "Value"))
            .map(|v| v as i32)
            .ok_or_else(|| format!("Missing value in GetFeatureValue(0x{id:08X})"))
    }

    pub fn set_feature_value(&self, id: u32, val: i32) -> Result<(), String> {
        let _ = self.exec_method(
            "LENOVO_OTHER_METHOD",
            "SetFeatureValue",
            &[("IDs", WmiArg::U32(id)), ("value", WmiArg::U32(val as u32))],
        )?;
        Ok(())
    }

    /// Masked GodMode capability getter (`id & 0xFFFF00FF`)
    pub fn get_godmode_value(&self, cap: u32) -> Result<i32, String> {
        self.get_feature_value(cap & 0xFFFF_00FF)
    }

    /// Masked GodMode capability setter (`id & 0xFFFF00FF`)
    pub fn set_godmode_value(&self, cap: u32, val: i32) -> Result<(), String> {
        self.set_feature_value(cap & 0xFFFF_00FF, val)
    }

    // --- LENOVO_FAN_METHOD ---

    pub fn fan_set_table(&self, bytes64: &[u8; 64]) -> Result<(), String> {
        let _ = self.exec_method(
            "LENOVO_FAN_METHOD",
            "Fan_Set_Table",
            &[("FanTable", WmiArg::ByteArray(bytes64.to_vec()))],
        )?;
        Ok(())
    }

    // --- LENOVO_LIGHTING_METHOD ---

    pub fn get_lighting_status(&self, lighting_id: u8) -> Result<(u8, u8), String> {
        let out = self
            .exec_method(
                "LENOVO_LIGHTING_METHOD",
                "Get_Lighting_Current_Status",
                &[("Lighting_ID", WmiArg::U8(lighting_id))],
            )?
            .ok_or_else(|| "No out params from Get_Lighting_Current_Status".to_string())?;
        let state_type = get_prop_i64(&out, "Current_State_Type").unwrap_or(0) as u8;
        let level = get_prop_i64(&out, "Current_Brightness_Level").unwrap_or(0) as u8;
        Ok((state_type, level))
    }

    pub fn set_lighting_status(
        &self,
        lighting_id: u8,
        state_type: u8,
        level: u8,
    ) -> Result<(), String> {
        let _ = self.exec_method(
            "LENOVO_LIGHTING_METHOD",
            "Set_Lighting_Current_Status",
            &[
                ("Lighting_ID", WmiArg::U8(lighting_id)),
                ("Current_State_Type", WmiArg::U8(state_type)),
                ("Current_Brightness_Level", WmiArg::U8(level)),
            ],
        )?;
        Ok(())
    }

    // --- Capability & Table queries (read once at startup!) ---

    pub fn read_capability_data_00(&self) -> Vec<u32> {
        self.query_wmi("SELECT IDs, Capability FROM LENOVO_CAPABILITY_DATA_00")
            .into_iter()
            .filter_map(|obj| {
                let cap = get_prop_i64(&obj, "Capability")?;
                if cap & 1 != 0 {
                    get_prop_i64(&obj, "IDs").map(|v| v as u32)
                } else {
                    None
                }
            })
            .collect()
    }

    pub fn read_capability_data_01(&self) -> Vec<RangeCapability> {
        self.query_wmi(
            "SELECT IDs, DefaultValue, MinValue, MaxValue, Step FROM LENOVO_CAPABILITY_DATA_01",
        )
        .into_iter()
        .filter_map(|obj| {
            Some(RangeCapability {
                id: get_prop_i64(&obj, "IDs")? as u32,
                default_value: get_prop_i64(&obj, "DefaultValue")? as i32,
                min: get_prop_i64(&obj, "MinValue")? as i32,
                max: get_prop_i64(&obj, "MaxValue")? as i32,
                step: get_prop_i64(&obj, "Step")? as i32,
            })
        })
        .collect()
    }

    pub fn read_discrete_data(&self) -> HashMap<u32, Vec<i32>> {
        let mut map: HashMap<u32, Vec<i32>> = HashMap::new();
        for obj in self.query_wmi("SELECT IDs, Value FROM LENOVO_DISCRETE_DATA") {
            if let (Some(id), Some(val)) = (get_prop_i64(&obj, "IDs"), get_prop_i64(&obj, "Value"))
            {
                map.entry(id as u32).or_default().push(val as i32);
            }
        }
        map
    }

    pub fn read_fan_table_data(&self) -> Vec<FanTableRow> {
        self.query_wmi(
            "SELECT Fan_Id, Sensor_ID, Mode, CurrentFanMinSpeed, CurrentFanMaxSpeed, FanTable_Data, SensorTable_Data FROM LENOVO_FAN_TABLE_DATA",
        )
        .into_iter()
        .filter_map(|obj| {
            Some(FanTableRow {
                fan_id: get_prop_i64(&obj, "Fan_Id")? as u8,
                sensor_id: get_prop_i64(&obj, "Sensor_ID")? as u8,
                mode: get_prop_i64(&obj, "Mode")? as u32,
                min_speed: get_prop_i64(&obj, "CurrentFanMinSpeed").unwrap_or(0) as u32,
                max_speed: get_prop_i64(&obj, "CurrentFanMaxSpeed").unwrap_or(5600) as u32,
                fan_speeds: get_prop_u16_vec(&obj, "FanTable_Data"),
                sensor_temps: get_prop_u16_vec(&obj, "SensorTable_Data"),
            })
        })
        .collect()
    }

    pub fn has_white_kb_lighting_wmi(&self) -> bool {
        !self
            .query_wmi("SELECT Lighting_Id FROM LENOVO_LIGHTING_DATA WHERE Lighting_Id = 0")
            .is_empty()
    }

    pub fn read_machine_info(&self) -> MachineInfo {
        let mut info = MachineInfo {
            smart_fan_version: self.gamezone_get_i32("IsSupportSmartFan").unwrap_or(-1),
            ..Default::default()
        };

        if let Some(cim) = &self.cimv2 {
            if let Some(cs) = query_objects(
                cim,
                "SELECT Manufacturer, Model, SystemFamily, TotalPhysicalMemory FROM Win32_ComputerSystem",
            )
            .into_iter()
            .next()
            {
                info.manufacturer = get_prop_string(&cs, "Manufacturer").unwrap_or_default();
                info.model = get_prop_string(&cs, "Model").unwrap_or_default();
                info.system_family = get_prop_string(&cs, "SystemFamily").unwrap_or_default();
                if let Some(mem_str) = get_prop_string(&cs, "TotalPhysicalMemory") {
                    if let Ok(bytes) = mem_str.parse::<u64>() {
                        info.ram_gb = ((bytes as f64) / (1024.0 * 1024.0 * 1024.0)).round() as u32;
                    }
                }
            }
            if let Some(bios) =
                query_objects(cim, "SELECT SMBIOSBIOSVersion FROM Win32_BIOS")
                    .into_iter()
                    .next()
            {
                info.bios_version =
                    get_prop_string(&bios, "SMBIOSBIOSVersion").unwrap_or_default();
            }
            if let Some(cpu) = query_objects(cim, "SELECT Name FROM Win32_Processor")
                .into_iter()
                .next()
            {
                info.cpu_name = get_prop_string(&cpu, "Name")
                    .unwrap_or_default()
                    .trim()
                    .to_string();
            }
            for vc in query_objects(cim, "SELECT Name FROM Win32_VideoController") {
                if let Some(name) = get_prop_string(&vc, "Name") {
                    if name.contains("NVIDIA") || name.contains("GeForce") || name.contains("RTX") {
                        info.gpu_name = name;
                        break;
                    }
                    if info.gpu_name.is_empty() && !name.contains("Virtual") {
                        info.gpu_name = name;
                    }
                }
            }
        }
        info
    }

    fn query_wmi(&self, wql_str: &str) -> Vec<IWbemClassObject> {
        query_objects(&self.wmi, wql_str)
    }
}

/// Zero-CPU blocking WMI event listener for `LENOVO_GAMEZONE_THERMAL_MODE_EVENT` (Fn+Q).
/// Spawns a lightweight daemon thread that sleeps inside the kernel until Fn+Q fires.
pub fn spawn_thermal_mode_watcher<F>(on_event: F)
where
    F: Fn(i32) + Send + 'static,
{
    std::thread::Builder::new()
        .name("wmi-thermal-watcher".into())
        .spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let Ok(locator) =
                CoCreateInstance::<_, IWbemLocator>(&WbemLocator, None, CLSCTX_INPROC_SERVER)
            else {
                return;
            };
            let Ok(wmi) = connect_namespace(&locator, "ROOT\\WMI") else {
                return;
            };

            let wql = BSTR::from("WQL");
            let query = BSTR::from("SELECT * FROM LENOVO_GAMEZONE_THERMAL_MODE_EVENT");
            let Ok(enumerator) = wmi.ExecNotificationQuery(
                &wql,
                &query,
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            ) else {
                return;
            };

            loop {
                let mut objs = [None];
                let mut returned = 0u32;
                let hr = enumerator.Next(WBEM_INFINITE, &mut objs, &mut returned);
                if hr.is_err() {
                    break;
                }
                if returned > 0 {
                    if let Some(obj) = objs[0].take() {
                        if let Some(mode) = get_prop_i64(&obj, "mode") {
                            on_event(mode as i32);
                        }
                    }
                }
            }
        })
        .ok();
}

unsafe fn connect_namespace(
    locator: &IWbemLocator,
    namespace: &str,
) -> Result<IWbemServices, String> {
    let ns = BSTR::from(namespace);
    let services = locator
        .ConnectServer(&ns, &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)
        .map_err(|e| format!("ConnectServer({namespace}): {e}"))?;

    let _ = CoSetProxyBlanket(
        &services,
        RPC_C_AUTHN_WINNT,
        RPC_C_AUTHZ_NONE,
        None,
        RPC_C_AUTHN_LEVEL_CALL,
        RPC_C_IMP_LEVEL_IMPERSONATE,
        None,
        EOAC_NONE,
    );
    Ok(services)
}

fn query_objects(services: &IWbemServices, wql_str: &str) -> Vec<IWbemClassObject> {
    let mut out = Vec::new();
    unsafe {
        let wql = BSTR::from("WQL");
        let query = BSTR::from(wql_str);
        let Ok(enumerator) = services.ExecQuery(
            &wql,
            &query,
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        ) else {
            return out;
        };

        loop {
            let mut objs = [None];
            let mut returned = 0u32;
            let hr = enumerator.Next(WBEM_INFINITE, &mut objs, &mut returned);
            if returned == 0 || hr.is_err() {
                break;
            }
            if let Some(obj) = objs[0].take() {
                out.push(obj);
            }
        }
    }
    out
}

enum WmiArg {
    U32(u32),
    U8(u8),
    ByteArray(Vec<u8>),
}

impl WmiArg {
    unsafe fn to_variant(&self) -> Result<VARIANT, String> {
        match self {
            WmiArg::U32(v) => Ok(VARIANT::from(*v as i32)),
            WmiArg::U8(v) => Ok(VARIANT::from(*v)),
            WmiArg::ByteArray(bytes) => {
                let psa = SafeArrayCreateVector(VT_UI1, 0, bytes.len() as u32);
                if psa.is_null() {
                    return Err("SafeArrayCreateVector failed".into());
                }
                let mut data_ptr: *mut core::ffi::c_void = ptr::null_mut();
                if SafeArrayAccessData(psa, &mut data_ptr).is_err() {
                    let _ = SafeArrayDestroy(psa);
                    return Err("SafeArrayAccessData failed".into());
                }
                ptr::copy_nonoverlapping(bytes.as_ptr(), data_ptr as *mut u8, bytes.len());
                let _ = SafeArrayUnaccessData(psa);

                let mut raw: windows_core::imp::VARIANT = std::mem::zeroed();
                raw.Anonymous.Anonymous.vt = VT_ARRAY.0 | VT_UI1.0;
                raw.Anonymous.Anonymous.Anonymous.parray = psa as *mut _;
                Ok(VARIANT::from_raw(raw))
            }
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn get_prop_variant(obj: &IWbemClassObject, name: &str) -> Option<VARIANT> {
    let w = to_wide(name);
    let mut var = VARIANT::default();
    if obj
        .Get(PCWSTR(w.as_ptr()), 0, &mut var, None, None)
        .is_ok()
    {
        Some(var)
    } else {
        None
    }
}

fn get_prop_i64(obj: &IWbemClassObject, name: &str) -> Option<i64> {
    unsafe {
        let var = get_prop_variant(obj, name)?;
        let inner = &var.as_raw().Anonymous.Anonymous;
        let vt = inner.vt;
        if vt == VT_I4.0 {
            Some(inner.Anonymous.lVal as i64)
        } else if vt == VT_UI4.0 {
            Some(inner.Anonymous.ulVal as i64)
        } else if vt == VT_UI1.0 {
            Some(inner.Anonymous.bVal as i64)
        } else if vt == VT_I2.0 {
            Some(inner.Anonymous.iVal as i64)
        } else if vt == VT_UI2.0 {
            Some(inner.Anonymous.uiVal as i64)
        } else if vt == VT_BOOL.0 {
            Some(if inner.Anonymous.boolVal != 0 { 1 } else { 0 })
        } else if vt == VT_BSTR.0 {
            BSTR::try_from(&var).ok()?.to_string().parse::<i64>().ok()
        } else {
            None
        }
    }
}

fn get_prop_string(obj: &IWbemClassObject, name: &str) -> Option<String> {
    unsafe {
        let var = get_prop_variant(obj, name)?;
        let inner = &var.as_raw().Anonymous.Anonymous;
        if inner.vt == VT_BSTR.0 {
            BSTR::try_from(&var).ok().map(|b| b.to_string())
        } else {
            None
        }
    }
}

fn get_prop_u16_vec(obj: &IWbemClassObject, name: &str) -> Vec<u16> {
    let mut out = Vec::new();
    unsafe {
        let Some(var) = get_prop_variant(obj, name) else {
            return out;
        };
        let inner = &var.as_raw().Anonymous.Anonymous;
        if (inner.vt & VT_ARRAY.0) != 0 {
            let psa = inner.Anonymous.parray as *const windows::Win32::System::Com::SAFEARRAY;
            if !psa.is_null() {
                if let (Ok(lb), Ok(ub)) = (SafeArrayGetLBound(psa, 1), SafeArrayGetUBound(psa, 1)) {
                    let elem_vt = inner.vt & !VT_ARRAY.0;
                    for i in lb..=ub {
                        if elem_vt == VT_I4.0 || elem_vt == VT_UI4.0 {
                            let mut v: i32 = 0;
                            if SafeArrayGetElement(psa, &i, &mut v as *mut _ as *mut _).is_ok() {
                                out.push(v.clamp(0, u16::MAX as i32) as u16);
                            }
                        } else if elem_vt == VT_UI2.0 || elem_vt == VT_I2.0 {
                            let mut v: u16 = 0;
                            if SafeArrayGetElement(psa, &i, &mut v as *mut _ as *mut _).is_ok() {
                                out.push(v);
                            }
                        } else if elem_vt == VT_UI1.0 {
                            let mut v: u8 = 0;
                            if SafeArrayGetElement(psa, &i, &mut v as *mut _ as *mut _).is_ok() {
                                out.push(v as u16);
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

#[allow(dead_code)]
fn _keep_pwstr(_: PWSTR) {}
