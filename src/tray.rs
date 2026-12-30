use crate::hardware::energy_drv::BatteryMode;
use crate::hardware::{HardwareSnapshot, PowerMode};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    PostMessageW, SetForegroundWindow, TrackPopupMenu, HICON, ICONINFO, MF_CHECKED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, WM_APP, WM_NULL,
};

pub const WM_TRAY_CALLBACK: u32 = WM_APP + 10;
const TRAY_UID: u32 = 1001;

// Menu command IDs
pub const CMD_SHOW_HIDE: u32 = 2001;
pub const CMD_MODE_QUIET: u32 = 2010;
pub const CMD_MODE_BALANCE: u32 = 2011;
pub const CMD_MODE_PERF: u32 = 2012;
pub const CMD_MODE_CUSTOM: u32 = 2013;
pub const CMD_BAT_CONSERVATION: u32 = 2020;
pub const CMD_BAT_NORMAL: u32 = 2021;
pub const CMD_BAT_RAPID: u32 = 2022;
pub const CMD_KILL_GPU: u32 = 2030;
pub const CMD_RESTART_GPU: u32 = 2031;
pub const CMD_FAN_FULL: u32 = 2032;
pub const CMD_REFRESH_BASE: u32 = 2100; // + hz
pub const CMD_EXIT: u32 = 2099;

pub struct TrayIcon {
    hwnd: HWND,
    current_icon: HICON,
    current_mode: PowerMode,
    added: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND, initial_mode: PowerMode) -> Self {
        let icon = create_mode_icon(initial_mode);
        let mut tray = Self {
            hwnd,
            current_icon: icon,
            current_mode: initial_mode,
            added: false,
        };
        tray.add_or_update(false, "LegionKit — 正在启动...");
        tray
    }

    pub fn update(&mut self, snap: &HardwareSnapshot) {
        if snap.power_mode != self.current_mode {
            let new_icon = create_mode_icon(snap.power_mode);
            if !self.current_icon.is_invalid() {
                unsafe {
                    let _ = DestroyIcon(self.current_icon);
                }
            }
            self.current_icon = new_icon;
            self.current_mode = snap.power_mode;
        }
        let tip = format!(
            "LegionKit · {} | 电量 {}% ({})",
            snap.power_mode.label(),
            snap.battery.percent,
            snap.battery_mode.label()
        );
        self.add_or_update(true, &tip);
    }

    pub fn re_add(&mut self) {
        self.added = false;
        self.add_or_update(false, "LegionKit");
    }

    fn add_or_update(&mut self, modify: bool, tip: &str) {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_UID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: self.current_icon,
            ..Default::default()
        };
        let tip_w: Vec<u16> = tip.encode_utf16().take(127).collect();
        for (dst, &src) in nid.szTip.iter_mut().zip(tip_w.iter()) {
            *dst = src;
        }
        unsafe {
            let action = if modify && self.added {
                NIM_MODIFY
            } else {
                NIM_ADD
            };
            if Shell_NotifyIconW(action, &nid).as_bool() {
                self.added = true;
            }
        }
    }

    pub fn show_context_menu(&self, snap: &HardwareSnapshot, is_visible: bool) -> Option<u32> {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return None;
            };

            append_str(
                menu,
                CMD_SHOW_HIDE,
                if is_visible { "隐藏主窗口" } else { "显示 LegionKit" },
                false,
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

            // Power modes submenu
            if let Ok(pm_menu) = CreatePopupMenu() {
                append_str(pm_menu, CMD_MODE_QUIET, "安静模式 (Quiet)", snap.power_mode == PowerMode::Quiet);
                append_str(pm_menu, CMD_MODE_BALANCE, "均衡模式 (Balance)", snap.power_mode == PowerMode::Balance);
                append_str(pm_menu, CMD_MODE_PERF, "野兽模式 (Performance)", snap.power_mode == PowerMode::Performance);
                if snap.supports_godmode {
                    append_str(pm_menu, CMD_MODE_CUSTOM, "自定义模式 (Custom)", snap.power_mode == PowerMode::Custom);
                }
                let title = to_wide(&format!("性能模式 · {}", snap.power_mode.label()));
                let _ = AppendMenuW(menu, MF_POPUP, pm_menu.0 as usize, PCWSTR(title.as_ptr()));
            }

            // Battery modes submenu
            if snap.supports_energy_drv {
                if let Ok(bat_menu) = CreatePopupMenu() {
                    append_str(bat_menu, CMD_BAT_CONSERVATION, "养护模式 (限充保护)", snap.battery_mode == BatteryMode::Conservation);
                    append_str(bat_menu, CMD_BAT_NORMAL, "常规充电", snap.battery_mode == BatteryMode::Normal);
                    append_str(bat_menu, CMD_BAT_RAPID, "快速充电", snap.battery_mode == BatteryMode::RapidCharge);
                    let title = to_wide(&format!("电池模式 · {}", snap.battery_mode.label()));
                    let _ = AppendMenuW(menu, MF_POPUP, bat_menu.0 as usize, PCWSTR(title.as_ptr()));
                }
            }

            // Refresh rates submenu
            if let Some(disp) = &snap.display {
                if disp.supported_hz.len() > 1 {
                    if let Ok(rr_menu) = CreatePopupMenu() {
                        for &hz in &disp.supported_hz {
                            append_str(
                                rr_menu,
                                CMD_REFRESH_BASE + hz,
                                &format!("{hz} Hz"),
                                disp.current_hz == hz,
                            );
                        }
                        let title = to_wide(&format!("屏幕刷新率 · {} Hz", disp.current_hz));
                        let _ = AppendMenuW(menu, MF_POPUP, rr_menu.0 as usize, PCWSTR(title.as_ptr()));
                    }
                }
            }

            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            append_str(menu, CMD_FAN_FULL, "风扇全速 (狂暴散热)", snap.fan_full_speed);
            append_str(menu, CMD_KILL_GPU, "强制休眠独显 (结束占用进程)", false);
            append_str(menu, CMD_RESTART_GPU, "重启独显设备", false);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            append_str(menu, CMD_EXIT, "退出 LegionKit", false);

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = PostMessageW(self.hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);

            if cmd.0 > 0 {
                Some(cmd.0 as u32)
            } else {
                None
            }
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.added {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_UID,
                ..Default::default()
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
        }
        if !self.current_icon.is_invalid() {
            unsafe {
                let _ = DestroyIcon(self.current_icon);
            }
        }
    }
}

unsafe fn append_str(
    menu: windows::Win32::UI::WindowsAndMessaging::HMENU,
    id: u32,
    text: &str,
    checked: bool,
) {
    let w = to_wide(text);
    let flags = if checked {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    };
    let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(w.as_ptr()));
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Renders a crisp 32×32 ARGB tray icon colored by the active Legion performance mode.
pub fn create_mode_icon(mode: PowerMode) -> HICON {
    let (ar, ag, ab) = mode.accent_rgb();
    let size = 32usize;
    let mut pixels = vec![0u32; size * size];

    let cx = 15.5f32;
    let cy = 15.5f32;
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32;
            let fy = y as f32;
            // Rounded square SDF
            let dx = (fx - cx).abs() - 10.5;
            let dy = (fy - cy).abs() - 10.5;
            let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - 4.0;
            let alpha_bg = (0.5 - dist).clamp(0.0, 1.0);
            if alpha_bg <= 0.0 {
                continue;
            }
            let border = ((dist + 1.8).max(0.0) / 1.8).clamp(0.0, 1.0);

            // Geometric Legion 'Y' SDF (3 segments)
            let d1 = seg_dist(fx, fy, 8.5, 8.5, 15.5, 16.5);
            let d2 = seg_dist(fx, fy, 22.5, 8.5, 15.5, 16.5);
            let d3 = seg_dist(fx, fy, 15.5, 16.5, 15.5, 24.5);
            let dy_min = d1.min(d2).min(d3);
            let y_alpha = (2.2 - dy_min).clamp(0.0, 1.0);

            // Composite: dark obsidian fill + accent border + bright accent 'Y'
            let bg_r = 18.0 * (1.0 - border * 0.75) + (ar as f32) * border * 0.75;
            let bg_g = 22.0 * (1.0 - border * 0.75) + (ag as f32) * border * 0.75;
            let bg_b = 30.0 * (1.0 - border * 0.75) + (ab as f32) * border * 0.75;

            let r = (bg_r * (1.0 - y_alpha) + (ar as f32) * y_alpha) as u32;
            let g = (bg_g * (1.0 - y_alpha) + (ag as f32) * y_alpha) as u32;
            let b = (bg_b * (1.0 - y_alpha) + (ab as f32) * y_alpha) as u32;
            let a = (alpha_bg * 255.0) as u32;

            // BGRA premultiplied
            pixels[y * size + x] = (a << 24) | ((r * a / 255) << 16) | ((g * a / 255) << 8) | (b * a / 255);
        }
    }

    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                biHeight: -(size as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(color_bmp) = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            return HICON::default();
        };
        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(pixels.as_ptr() as *const u8, bits as *mut u8, pixels.len() * 4);
        }
        let mask_bmp = CreateBitmap(size as i32, size as i32, 1, 1, None);
        let ii = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let hicon = CreateIconIndirect(&ii).unwrap_or_default();
        let _ = DeleteObject(color_bmp);
        let _ = DeleteObject(mask_bmp);
        hicon
    }
}

fn seg_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay).max(0.0001)).clamp(0.0, 1.0);
    (pax - bax * h).hypot(pay - bay * h)
}
