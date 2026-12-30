use std::collections::BTreeSet;
use std::mem::size_of;
use windows::core::PCWSTR;
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo, GetDisplayConfigBufferSizes,
    QueryDisplayConfig, DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE,
    DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_MODE_INFO,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, LUID};
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplayDevicesW, EnumDisplaySettingsExW, CDS_UPDATEREGISTRY,
    DEVMODEW, DISPLAY_DEVICEW, DISP_CHANGE_SUCCESSFUL, DM_DISPLAYFREQUENCY, ENUM_CURRENT_SETTINGS,
    ENUM_DISPLAY_SETTINGS_FLAGS,
};

#[derive(Debug, Clone, Default)]
pub struct DisplayInfo {
    pub gdi_device_name: String,
    pub friendly_name: String,
    pub adapter_id: LUID,
    pub target_id: u32,
    pub width: u32,
    pub height: u32,
    pub current_hz: u32,
    pub supported_hz: Vec<u32>,
    pub hdr_supported: bool,
    pub hdr_enabled: bool,
    pub is_internal: bool,
}

/// Detect the laptop's built-in display (falling back to primary active physical display),
/// along with its current resolution, supported refresh rates, and HDR state.
pub fn query_primary_display() -> Option<DisplayInfo> {
    unsafe {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
            != ERROR_SUCCESS
            || path_count == 0
        {
            return None;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        ) != ERROR_SUCCESS
        {
            return None;
        }
        paths.truncate(path_count as usize);

        let mut candidates: Vec<(DisplayInfo, bool)> = Vec::new();
        for p in &paths {
            let mut target_name = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: p.targetInfo.adapterId,
                    id: p.targetInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut target_name.header) != 0 {
                continue;
            }

            let mut source_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: p.sourceInfo.adapterId,
                    id: p.sourceInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut source_name.header) != 0 {
                continue;
            }

            let gdi_name = utf16_z(&source_name.viewGdiDeviceName);
            let friendly = utf16_z(&target_name.monitorFriendlyDeviceName);
            let adapter_desc = query_adapter_string(&gdi_name);
            let is_virtual = is_virtual_display(&adapter_desc, &friendly);

            let tech = target_name.outputTechnology;
            let is_internal = !is_virtual
                && (tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
                    || tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED);

            let (width, height, cur_hz, rates) = query_gdi_modes(&gdi_name);
            if width == 0 || height == 0 {
                continue;
            }

            let (hdr_supported, hdr_enabled) =
                query_hdr_info(p.targetInfo.adapterId, p.targetInfo.id);

            candidates.push((
                DisplayInfo {
                    gdi_device_name: gdi_name,
                    friendly_name: if friendly.is_empty() {
                        if is_internal {
                            "内置屏幕".into()
                        } else {
                            adapter_desc
                        }
                    } else {
                        friendly
                    },
                    adapter_id: p.targetInfo.adapterId,
                    target_id: p.targetInfo.id,
                    width,
                    height,
                    current_hz: cur_hz,
                    supported_hz: rates,
                    hdr_supported,
                    hdr_enabled,
                    is_internal,
                },
                is_virtual,
            ));
        }

        // Strongly prefer real hardware internal display, then real hardware display, never virtual drivers!
        candidates
            .into_iter()
            .max_by_key(|(d, is_virtual)| {
                (!*is_virtual, d.is_internal, d.current_hz, d.supported_hz.len())
            })
            .map(|(d, _)| d)
    }
}

pub fn set_refresh_rate(gdi_device_name: &str, target_hz: u32) -> Result<(), String> {
    let dev_w: Vec<u16> = gdi_device_name.encode_utf16().chain(Some(0)).collect();
    let mut dm = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    unsafe {
        if !EnumDisplaySettingsExW(
            PCWSTR(dev_w.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut dm,
            ENUM_DISPLAY_SETTINGS_FLAGS(0),
        )
        .as_bool()
        {
            return Err("无法读取当前显示模式".into());
        }
        if dm.dmDisplayFrequency == target_hz {
            return Ok(());
        }
        dm.dmDisplayFrequency = target_hz;
        dm.dmFields = DM_DISPLAYFREQUENCY;
        let res = ChangeDisplaySettingsExW(
            PCWSTR(dev_w.as_ptr()),
            Some(&dm),
            None,
            CDS_UPDATEREGISTRY,
            None,
        );
        if res == DISP_CHANGE_SUCCESSFUL {
            Ok(())
        } else {
            Err(format!("切换刷新率失败 (code={})", res.0))
        }
    }
}

pub fn set_hdr_enabled(adapter_id: LUID, target_id: u32, enable: bool) -> Result<(), String> {
    unsafe {
        let mut req = DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE,
                size: size_of::<DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE>() as u32,
                adapterId: adapter_id,
                id: target_id,
            },
            Anonymous: windows::Win32::Devices::Display::DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE_0 {
                value: if enable { 1 } else { 0 },
            },
        };
        let rc = DisplayConfigSetDeviceInfo(&mut req.header);
        if rc == 0 {
            Ok(())
        } else {
            Err(format!("切换 HDR 失败 (code={rc})"))
        }
    }
}

fn query_hdr_info(adapter_id: LUID, target_id: u32) -> (bool, bool) {
    unsafe {
        let mut info = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
                size: size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32,
                adapterId: adapter_id,
                id: target_id,
            },
            ..Default::default()
        };
        if DisplayConfigGetDeviceInfo(&mut info.header) != 0 {
            return (false, false);
        }
        let bits = info.Anonymous.value;
        let supported = (bits & 1) != 0;
        let enabled = (bits & 2) != 0;
        (supported, enabled)
    }
}

fn query_gdi_modes(gdi_device_name: &str) -> (u32, u32, u32, Vec<u32>) {
    let dev_w: Vec<u16> = gdi_device_name.encode_utf16().chain(Some(0)).collect();
    let mut cur = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    unsafe {
        if !EnumDisplaySettingsExW(
            PCWSTR(dev_w.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut cur,
            ENUM_DISPLAY_SETTINGS_FLAGS(0),
        )
        .as_bool()
        {
            return (0, 0, 0, Vec::new());
        }

        let cur_w = cur.dmPelsWidth;
        let cur_h = cur.dmPelsHeight;
        let cur_bpp = cur.dmBitsPerPel;
        let cur_hz = cur.dmDisplayFrequency;

        let mut rates = BTreeSet::new();
        if cur_hz > 0 {
            rates.insert(cur_hz);
        }

        let mut idx = 0u32;
        loop {
            let mut dm = DEVMODEW {
                dmSize: size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            if !EnumDisplaySettingsExW(
                PCWSTR(dev_w.as_ptr()),
                windows::Win32::Graphics::Gdi::ENUM_DISPLAY_SETTINGS_MODE(idx),
                &mut dm,
                ENUM_DISPLAY_SETTINGS_FLAGS(0),
            )
            .as_bool()
            {
                break;
            }
            if dm.dmPelsWidth == cur_w
                && dm.dmPelsHeight == cur_h
                && dm.dmBitsPerPel == cur_bpp
                && dm.dmDisplayFrequency >= 40
            {
                rates.insert(dm.dmDisplayFrequency);
            }
            idx += 1;
        }

        (cur_w, cur_h, cur_hz, rates.into_iter().collect())
    }
}

fn query_adapter_string(gdi_device_name: &str) -> String {
    let mut idx = 0u32;
    loop {
        let mut dd = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), idx, &mut dd, 0).as_bool() } {
            break;
        }
        if utf16_z(&dd.DeviceName).eq_ignore_ascii_case(gdi_device_name) {
            return utf16_z(&dd.DeviceString);
        }
        idx += 1;
    }
    String::new()
}

fn is_virtual_display(adapter_desc: &str, friendly: &str) -> bool {
    let a = adapter_desc.to_ascii_lowercase();
    let f = friendly.to_ascii_lowercase();
    for kw in [
        "virtual",
        "idd",
        "mumu",
        "todesk",
        "gameviewer",
        "parsec",
        "sunshine",
        "spacedesk",
        "mikethetech",
        "basic display",
    ] {
        if a.contains(kw) || f.contains(kw) {
            return true;
        }
    }
    false
}

fn utf16_z(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..end])
}
