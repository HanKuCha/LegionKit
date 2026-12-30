pub mod text;
pub mod theme;
pub mod views;
pub mod widgets;

use crate::automation::AutomationEngine;
use crate::config::{AppConfig, ThemePreference};
use crate::hardware::energy_drv::BatteryMode;
use crate::hardware::godmode::sanitize_fan_table;
use crate::hardware::wmi_client::spawn_thermal_mode_watcher;
use crate::hardware::{HardwareHandle, HardwareSnapshot, HwCommand, HwEvent, PowerMode};
use crate::osd::OsdOverlay;
use crate::tray::{
    create_mode_icon, TrayIcon, CMD_BAT_CONSERVATION, CMD_BAT_NORMAL, CMD_BAT_RAPID, CMD_EXIT,
    CMD_FAN_FULL, CMD_KILL_GPU, CMD_MODE_BALANCE, CMD_MODE_CUSTOM, CMD_MODE_PERF, CMD_MODE_QUIET,
    CMD_REFRESH_BASE, CMD_RESTART_GPU, CMD_SHOW_HIDE, WM_TRAY_CALLBACK,
};
use crate::ui::text::{TextDrawCmd, TextEngine};
use crate::ui::theme::Theme;
use crate::ui::views::{render_content, render_sidebar, render_toast_bar, SIDEBAR_W};
use crate::ui::widgets::{DragTarget, HitRegion, NavTab, Rect, TextFormats, UiAction, UiCtx};

use std::cell::RefCell;
use std::collections::VecDeque;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Arc, Mutex};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EndPaint,
    InvalidateRect, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
    HDC, HGDIOBJ, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetSystemMetrics, GetWindowRect, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage,
    RegisterClassW, RegisterWindowMessageW, SendMessageW, SetForegroundWindow, SetTimer,
    ShowWindow, TranslateMessage, HICON, ICON_BIG, ICON_SMALL, IDC_ARROW, IDC_HAND, MINMAXINFO,
    MSG, PBT_APMPOWERSTATUSCHANGE, SIZE_MINIMIZED, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_RESTORE,
    SW_SHOW, WM_APP, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_POWERBROADCAST,
    WM_PRINTCLIENT, WM_RBUTTONUP, WM_SETCURSOR, WM_SETICON, WM_SETTINGCHANGE, WM_SIZE, WM_TIMER,
    WNDCLASSW, WS_EX_APPWINDOW, WS_OVERLAPPEDWINDOW,
};

pub const WINDOW_CLASS_NAME: &str = "LegionKitMainWindowClass";
pub const WM_APP_HW_EVENT: u32 = WM_APP + 1;
pub const WM_APP_THERMAL_WMI: u32 = WM_APP + 2;
pub const WM_APP_SHOW_EXISTING: u32 = WM_APP + 3;
const TOAST_CLEAR_TIMER: usize = 7101;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[repr(C)]
#[derive(Default)]
struct ProcessMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

#[link(name = "kernel32")]
extern "system" {
    fn K32GetProcessMemoryInfo(
        process: windows::Win32::Foundation::HANDLE,
        ppsmemcounters: *mut ProcessMemoryCounters,
        cb: u32,
    ) -> i32;
    fn SetProcessWorkingSetSize(
        process: windows::Win32::Foundation::HANDLE,
        min_size: usize,
        max_size: usize,
    ) -> i32;
}

fn trim_working_set() {
    unsafe {
        let h = GetCurrentProcess();
        let _ = SetProcessWorkingSetSize(h, usize::MAX, usize::MAX);
    }
}

fn current_working_set_mb() -> f32 {
    let mut pmc = ProcessMemoryCounters {
        cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
        ..Default::default()
    };
    unsafe {
        let h = GetCurrentProcess();
        if K32GetProcessMemoryInfo(h, &mut pmc, pmc.cb) != 0 {
            return pmc.working_set_size as f32 / (1024.0 * 1024.0);
        }
    }
    0.0
}

struct AppState {
    hwnd: HWND,
    d2d_factory: ID2D1Factory,
    text_engine: TextEngine,
    rt: Option<ID2D1DCRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    back_dc: HDC,
    back_bmp: HBITMAP,
    back_old: HGDIOBJ,
    back_bits: *mut u8,
    back_w: i32,
    back_h: i32,
    text_cmds: Vec<TextDrawCmd>,
    toast_cmds: Vec<TextDrawCmd>,
    dpi: f32,
    theme: Theme,
    cfg: AppConfig,
    hw: HardwareHandle,
    snap: HardwareSnapshot,
    event_queue: Arc<Mutex<VecDeque<HwEvent>>>,
    tray: Option<TrayIcon>,
    osd: Option<OsdOverlay>,
    automation: AutomationEngine,
    wm_taskbar_created: u32,

    visible: bool,
    active_tab: NavTab,
    scroll_y: f32,
    content_height: f32,
    mouse_x: f32,
    mouse_y: f32,
    hovered_id: u32,
    hits: Vec<HitRegion>,
    active_drag: Option<DragTarget>,
    window_icon: HICON,
}

thread_local! {
    static APP: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

pub fn run_app(start_minimized: bool) -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let cfg = AppConfig::load_or_init();
    let theme = Theme::resolve(cfg.theme);

    let d2d_factory: ID2D1Factory =
        unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
            .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;
    let text_engine = TextEngine::new(cfg.font_preference)?;

    let hinst = unsafe { GetModuleHandleW(None).map_err(|e| e.to_string())? };
    let cls_w: Vec<u16> = WINDOW_CLASS_NAME.encode_utf16().chain(Some(0)).collect();
    let title_w: Vec<u16> = "LegionKit · 联想拯救者轻量化工具箱\0".encode_utf16().collect();
    let app_icon = create_mode_icon(PowerMode::Quiet);

    unsafe {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: app_icon,
            lpszClassName: PCWSTR(cls_w.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
    }

    let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let sys_dpi = unsafe {
        let d = GetDpiForSystem();
        if d > 0 { d as f32 } else { 96.0 }
    };
    let init_scale = sys_dpi / 96.0;
    let init_w = ((cfg.window_width.clamp(860, 1400) as f32) * init_scale).round() as i32;
    let init_h = ((cfg.window_height.clamp(600, 1000) as f32) * init_scale).round() as i32;
    let init_w = init_w.min((sw - 40).max(860));
    let init_h = init_h.min((sh - 60).max(600));
    let pos_x = (sw - init_w) / 2;
    let pos_y = (sh - init_h) / 2;

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_APPWINDOW,
            PCWSTR(cls_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            pos_x,
            pos_y,
            init_w,
            init_h,
            None,
            None,
            hinst,
            None,
        )
        .map_err(|e| format!("CreateWindowExW failed: {e}"))?
    };

    unsafe {
        SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(app_icon.0 as isize));
        SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(app_icon.0 as isize));
    }
    theme.apply_window_chrome(hwnd);

    let dpi = unsafe {
        let d = GetDpiForWindow(hwnd);
        if d > 0 { d as f32 } else { 96.0 }
    };

    // Event queue bridged from background worker -> Win32 UI thread
    let event_queue: Arc<Mutex<VecDeque<HwEvent>>> = Arc::new(Mutex::new(VecDeque::new()));
    let eq_clone = Arc::clone(&event_queue);
    let hwnd_raw = hwnd.0 as isize;
    let hw = crate::hardware::start_hardware_worker(&cfg, move |ev| {
        if let Ok(mut q) = eq_clone.lock() {
            q.push_back(ev);
        }
        unsafe {
            let _ = PostMessageW(
                HWND(hwnd_raw as *mut _),
                WM_APP_HW_EVENT,
                WPARAM(0),
                LPARAM(0),
            );
        }
    });

    // Zero-CPU WMI Fn+Q thermal mode event watcher
    let hwnd_raw_wmi = hwnd.0 as isize;
    spawn_thermal_mode_watcher(move |raw_mode| unsafe {
        let _ = PostMessageW(
            HWND(hwnd_raw_wmi as *mut _),
            WM_APP_THERMAL_WMI,
            WPARAM(raw_mode as usize),
            LPARAM(0),
        );
    });

    let taskbar_msg_w: Vec<u16> = "TaskbarCreated\0".encode_utf16().collect();
    let wm_taskbar_created = unsafe { RegisterWindowMessageW(PCWSTR(taskbar_msg_w.as_ptr())) };

    let tray = TrayIcon::new(hwnd, PowerMode::Balance);
    let osd = OsdOverlay::new();
    let snap = hw.snapshot();

    let state = AppState {
        hwnd,
        d2d_factory,
        text_engine,
        rt: None,
        brush: None,
        back_dc: HDC::default(),
        back_bmp: HBITMAP::default(),
        back_old: HGDIOBJ::default(),
        back_bits: std::ptr::null_mut(),
        back_w: 0,
        back_h: 0,
        text_cmds: Vec::with_capacity(96),
        toast_cmds: Vec::with_capacity(4),
        dpi,
        theme,
        cfg,
        hw,
        snap,
        event_queue,
        tray: Some(tray),
        osd,
        automation: AutomationEngine::new(),
        wm_taskbar_created,
        visible: !start_minimized,
        active_tab: NavTab::Dashboard,
        scroll_y: 0.0,
        content_height: 0.0,
        mouse_x: -1.0,
        mouse_y: -1.0,
        hovered_id: 0,
        hits: Vec::with_capacity(64),
        active_drag: None,
        window_icon: app_icon,
    };

    APP.with(|cell| {
        *cell.borrow_mut() = Some(state);
    });

    if !start_minimized {
        show_main_window();
    }

    // Pure event-driven Win32 message loop (0.00% CPU when idle!)
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    APP.with(|cell| {
        if let Some(mut st) = cell.borrow_mut().take() {
            st.free_backbuffer();
            st.hw.send(HwCommand::Shutdown);
            st.cfg.save();
            st.tray.take();
        }
    });

    Ok(())
}

fn show_main_window() {
    let hwnd = APP.with(|cell| {
        if let Ok(mut b) = cell.try_borrow_mut() {
            if let Some(st) = b.as_mut() {
                st.visible = true;
                st.hw.send(HwCommand::SetPollingActive(true));
                return Some(st.hwnd);
            }
        }
        None
    });
    if let Some(hwnd) = hwnd {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
}

fn hide_main_window() {
    let hwnd = APP.with(|cell| {
        if let Ok(mut b) = cell.try_borrow_mut() {
            if let Some(st) = b.as_mut() {
                st.visible = false;
                // Free offscreen GDI backbuffer and stop all sensor polling -> minimal RAM & 0.00% CPU in tray!
                st.free_backbuffer();
                st.hw.send(HwCommand::SetPollingActive(false));
                return Some(st.hwnd);
            }
        }
        None
    });
    if let Some(hwnd) = hwnd {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        trim_working_set();
    }
}

impl AppState {
    fn free_backbuffer(&mut self) {
        unsafe {
            if !self.back_dc.is_invalid() {
                if !self.back_old.is_invalid() {
                    SelectObject(self.back_dc, self.back_old);
                }
                let _ = DeleteDC(self.back_dc);
                self.back_dc = HDC::default();
            }
            if !self.back_bmp.is_invalid() {
                let _ = DeleteObject(self.back_bmp);
                self.back_bmp = HBITMAP::default();
            }
            self.back_old = HGDIOBJ::default();
            self.back_bits = std::ptr::null_mut();
            self.back_w = 0;
            self.back_h = 0;
        }
    }

    fn ensure_backbuffer(&mut self, target_hdc: HDC, w: i32, h: i32) -> bool {
        if !self.back_dc.is_invalid() && self.back_w == w && self.back_h == h {
            return true;
        }
        self.free_backbuffer();
        unsafe {
            let dc = CreateCompatibleDC(target_hdc);
            if dc.is_invalid() {
                return false;
            }
            // Guaranteed 32-bit BGRA DIB section (immune to HDR 10-bit surface ClearType artifacts)
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(dc);
                return false;
            };
            if bmp.is_invalid() {
                let _ = DeleteDC(dc);
                return false;
            }
            let old = SelectObject(dc, bmp);
            self.back_dc = dc;
            self.back_bmp = bmp;
            self.back_old = old;
            self.back_bits = bits as *mut u8;
            self.back_w = w;
            self.back_h = h;
            true
        }
    }

    fn ensure_rt(&mut self) -> Option<(ID2D1DCRenderTarget, ID2D1SolidColorBrush)> {
        if let (Some(rt), Some(br)) = (&self.rt, &self.brush) {
            return Some((rt.clone(), br.clone()));
        }
        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: self.dpi,
            dpiY: self.dpi,
            usage: D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE,
            ..Default::default()
        };
        let rt = unsafe { self.d2d_factory.CreateDCRenderTarget(&rt_props).ok()? };
        let br = unsafe { rt.CreateSolidColorBrush(&self.theme.text, None).ok()? };
        unsafe {
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        self.rt = Some(rt.clone());
        self.brush = Some(br.clone());
        Some((rt, br))
    }

    fn client_dip_size(&self) -> (f32, f32) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let scale = self.dpi / 96.0;
        (
            (rc.right - rc.left).max(1) as f32 / scale,
            (rc.bottom - rc.top).max(1) as f32 / scale,
        )
    }

    fn invalidate(&self) {
        if self.visible {
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, false);
            }
        }
    }

    fn paint_to_hdc(&mut self, target_hdc: HDC) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let px_w = (rc.right - rc.left).max(1);
        let px_h = (rc.bottom - rc.top).max(1);

        let Some((rt, brush)) = self.ensure_rt() else {
            return;
        };
        if !self.ensure_backbuffer(target_hdc, px_w, px_h) {
            return;
        }

        let scale = (self.dpi / 96.0).max(1.0);
        let win_w = px_w as f32 / scale;
        let win_h = px_h as f32 / scale;
        let mem_mb = current_working_set_mb();

        self.hits.clear();
        self.text_cmds.clear();
        self.toast_cmds.clear();
        let max_scroll = (self.content_height - win_h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
        let has_noto = self.text_engine.has_noto_sans;

        unsafe {
            let bind_rc = RECT {
                left: 0,
                top: 0,
                right: px_w,
                bottom: px_h,
            };
            if rt.BindDC(self.back_dc, &bind_rc).is_ok() {
                rt.SetDpi(self.dpi, self.dpi);
                rt.BeginDraw();
                rt.Clear(Some(&self.theme.bg));

                let full_clip = Rect::new(0.0, 0.0, win_w, win_h);
                let viewport = Rect::new(SIDEBAR_W, 0.0, (win_w - SIDEBAR_W).max(200.0), win_h);
                let total_h = {
                    let mut ui = UiCtx {
                        rt: &rt,
                        brush: &brush,
                        fmt: TextFormats::default_styles(),
                        theme: self.theme,
                        mouse_x: self.mouse_x,
                        mouse_y: self.mouse_y,
                        hits: &mut self.hits,
                        texts: RefCell::new(&mut self.text_cmds),
                        next_id: 0,
                        clip_rect: full_clip,
                        clip_min_y: 0.0,
                        clip_max_y: win_h,
                        has_noto_sans: has_noto,
                    };

                    // Pass 1a: Sidebar shapes & queued text
                    render_sidebar(&mut ui, win_h, self.active_tab, &self.snap, mem_mb);

                    // Pass 1b: Clipped Scrollable Content Viewport shapes & queued text
                    ui.clip_rect = viewport;
                    rt.PushAxisAlignedClip(
                        &D2D_RECT_F {
                            left: viewport.x,
                            top: viewport.y,
                            right: viewport.x + viewport.w,
                            bottom: viewport.y + viewport.h,
                        },
                        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    );
                    let th = render_content(
                        &mut ui,
                        viewport,
                        self.scroll_y,
                        self.active_tab,
                        &self.snap,
                        &self.cfg,
                        mem_mb,
                    );
                    rt.PopAxisAlignedClip();

                    // Thin Fluent Scrollbar
                    if th > win_h + 2.0 {
                        let ratio = (win_h / th).clamp(0.12, 1.0);
                        let bar_h = (win_h - 16.0) * ratio;
                        let max_s = (th - win_h).max(1.0);
                        let bar_y = 8.0 + (self.scroll_y / max_s) * (win_h - 16.0 - bar_h);
                        ui.fill_rrect(
                            Rect::new(win_w - 8.0, bar_y, 4.0, bar_h),
                            2.0,
                            self.theme.track,
                        );
                    }
                    th
                };
                self.content_height = total_h;

                if rt.EndDraw(None, None).is_err() {
                    self.rt = None;
                    self.brush = None;
                } else {
                    // Pass 2: Composite all Sidebar + Content text directly onto BGRA DIB
                    // using our Argus/Arke/Windows Terminal DirectWrite pipeline!
                    self.text_engine.draw_batch(
                        &self.text_cmds,
                        self.back_bits,
                        px_w,
                        px_h,
                        scale,
                        self.cfg.text_render_mode,
                    );

                    // Pass 3: Optional Toast Bar overlay (drawn AFTER content text so it sits cleanly on top!)
                    let toast_active = self
                        .snap
                        .last_toast
                        .as_ref()
                        .map(|(_, when)| when.elapsed().as_secs_f32() <= 4.2)
                        .unwrap_or(false);
                    if toast_active && rt.BindDC(self.back_dc, &bind_rc).is_ok() {
                        rt.SetDpi(self.dpi, self.dpi);
                        rt.BeginDraw();
                        {
                            let mut ui = UiCtx {
                                rt: &rt,
                                brush: &brush,
                                fmt: TextFormats::default_styles(),
                                theme: self.theme,
                                mouse_x: -1.0,
                                mouse_y: -1.0,
                                hits: &mut self.hits,
                                texts: RefCell::new(&mut self.toast_cmds),
                                next_id: 9000,
                                clip_rect: full_clip,
                                clip_min_y: 0.0,
                                clip_max_y: win_h,
                                has_noto_sans: has_noto,
                            };
                            render_toast_bar(&mut ui, win_w, win_h, &self.snap);
                        }
                        if rt.EndDraw(None, None).is_ok() {
                            self.text_engine.draw_batch(
                                &self.toast_cmds,
                                self.back_bits,
                                px_w,
                                px_h,
                                scale,
                                self.cfg.text_render_mode,
                            );
                        }
                    }
                }
                let _ = BitBlt(target_hdc, 0, 0, px_w, px_h, self.back_dc, 0, 0, SRCCOPY);
            }
        }
    }

    fn paint(&mut self) {
        let mut ps = PAINTSTRUCT::default();
        let hdc = unsafe { BeginPaint(self.hwnd, &mut ps) };
        if !hdc.is_invalid() {
            self.paint_to_hdc(hdc);
        }
        unsafe {
            let _ = EndPaint(self.hwnd, &ps);
        }
    }

    fn apply_drag(&mut self, mx: f32, my: f32) -> bool {
        let Some(drag) = self.active_drag.clone() else {
            return false;
        };
        match drag {
            DragTarget::GodModeSlider {
                key,
                track_x,
                track_w,
            } => {
                let Some(param) = self
                    .snap
                    .godmode_caps
                    .params
                    .iter()
                    .find(|p| p.key == key)
                    .cloned()
                else {
                    return false;
                };
                let t = ((mx - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                let new_val = param.from_normalized(t);
                let preset = self.cfg.active_preset_mut();
                let prev = preset.values.get(&key).copied().unwrap_or(param.value);
                if prev != new_val {
                    preset.values.insert(key, new_val);
                    return true;
                }
                false
            }
            DragTarget::FanPoint {
                index,
                plot_y,
                plot_h,
            } => {
                let t = (1.0 - (my - plot_y) / plot_h.max(1.0)).clamp(0.0, 1.0);
                let raw_lvl = (t * 10.0).round().clamp(1.0, 10.0) as u16;
                let preset = self.cfg.active_preset_mut();
                let mut table = preset.fan_table;
                table[index] = raw_lvl;
                // Keep monotonic while preserving user's dragged node as anchor
                for i in (0..index).rev() {
                    if table[i] > table[i + 1] {
                        table[i] = table[i + 1];
                    }
                }
                for i in (index + 1)..10 {
                    if table[i] < table[i - 1] {
                        table[i] = table[i - 1];
                    }
                }
                let safe = sanitize_fan_table(table);
                if safe != preset.fan_table {
                    preset.fan_table = safe;
                    return true;
                }
                false
            }
        }
    }

    fn execute_action(&mut self, action: UiAction) {
        match action {
            UiAction::SelectTab(tab) => {
                self.active_tab = tab;
                self.scroll_y = 0.0;
                self.invalidate();
            }
            UiAction::SetPowerMode(mode) => {
                let plan = self.cfg.mapped_power_plan(mode);
                self.hw.send(HwCommand::SetPowerMode(mode, plan));
            }
            UiAction::ToggleAiMode => {
                self.hw.send(HwCommand::SetAiMode(!self.snap.ai_mode_enabled));
            }
            UiAction::SetHybridMode(m) => {
                self.hw.send(HwCommand::SetHybridMode(m));
            }
            UiAction::SetBatteryMode(m) => {
                self.hw.send(HwCommand::SetBatteryMode(m));
            }
            UiAction::SetAlwaysOnUsb(m) => {
                self.hw.send(HwCommand::SetAlwaysOnUsb(m));
            }
            UiAction::ToggleOverDrive => {
                self.hw.send(HwCommand::SetOverDrive(!self.snap.overdrive));
            }
            UiAction::ToggleTouchpad => {
                self.hw
                    .send(HwCommand::SetTouchpadLock(!self.snap.touchpad_locked));
            }
            UiAction::ToggleWinKey => {
                self.hw
                    .send(HwCommand::SetWinKeyLock(!self.snap.winkey_disabled));
            }
            UiAction::ToggleFnLock => {
                self.hw.send(HwCommand::SetFnLock(!self.snap.fn_lock));
            }
            UiAction::ToggleFlipToStart => {
                self.hw
                    .send(HwCommand::SetFlipToStart(!self.snap.flip_to_start));
            }
            UiAction::ToggleInstantBootAc => {
                self.hw.send(HwCommand::SetInstantBoot(
                    !self.snap.instant_boot_ac,
                    self.snap.instant_boot_usb_pd,
                ));
            }
            UiAction::ToggleInstantBootUsbPd => {
                self.hw.send(HwCommand::SetInstantBoot(
                    self.snap.instant_boot_ac,
                    !self.snap.instant_boot_usb_pd,
                ));
            }
            UiAction::SetWhiteKb(lvl) => {
                self.hw.send(HwCommand::SetWhiteKb(lvl));
            }
            UiAction::SetRefreshRate(hz) => {
                self.hw.send(HwCommand::SetRefreshRate(hz));
            }
            UiAction::ToggleHdr => {
                if let Some(d) = &self.snap.display {
                    self.hw.send(HwCommand::SetHdr(!d.hdr_enabled));
                }
            }
            UiAction::ToggleFanFullSpeed => {
                let next = !self.snap.fan_full_speed;
                self.cfg.active_preset_mut().fan_full_speed = next;
                self.cfg.save();
                self.hw.send(HwCommand::SetFanFullSpeed(next));
            }
            UiAction::ApplyGodMode => {
                let preset = self.cfg.active_preset().clone();
                self.cfg.save();
                self.hw.send(HwCommand::ApplyGodMode(preset));
            }
            UiAction::ResetGodModeDefaults => {
                let params = self.snap.godmode_caps.params.clone();
                let preset = self.cfg.active_preset_mut();
                preset.values.clear();
                for p in &params {
                    preset.values.insert(p.key.clone(), p.default_value);
                }
                preset.fan_table = [1, 2, 3, 3, 3, 3, 3, 3, 3, 5];
                preset.fan_full_speed = false;
                self.cfg.save();
                self.invalidate();
            }
            UiAction::SetFanCurvePreset(kind) => {
                let curve = match kind {
                    0 => [1, 1, 1, 2, 2, 2, 3, 3, 4, 6], // Quiet
                    2 => [2, 3, 4, 5, 6, 7, 8, 9, 10, 10], // Aggressive
                    _ => [1, 2, 3, 3, 4, 5, 5, 6, 7, 9], // Balanced
                };
                let preset = self.cfg.active_preset_mut();
                preset.fan_table = sanitize_fan_table(curve);
                preset.fan_full_speed = false;
                self.cfg.save();
                self.invalidate();
            }
            UiAction::KillGpuProcesses => {
                self.hw.send(HwCommand::KillGpuProcesses);
            }
            UiAction::RestartGpu => {
                self.hw.send(HwCommand::RestartGpu);
            }
            UiAction::SetPowerPlan(guid) => {
                self.hw.send(HwCommand::SetWindowsPowerPlan(guid));
            }
            UiAction::TogglePowerPlanMapping => {
                self.cfg.power_plan_mapping_enabled = !self.cfg.power_plan_mapping_enabled;
                self.cfg.save();
                self.invalidate();
            }
            UiAction::ToggleAutorun => {
                self.hw.send(HwCommand::SetAutorun(!self.snap.autorun_enabled));
            }
            UiAction::ToggleMinimizeOnClose => {
                self.cfg.minimize_on_close = !self.cfg.minimize_on_close;
                self.cfg.save();
                self.invalidate();
            }
            UiAction::ToggleShowOsd => {
                self.cfg.show_osd = !self.cfg.show_osd;
                self.cfg.save();
                self.invalidate();
            }
            UiAction::SetTheme(pref) => {
                self.cfg.theme = pref;
                self.cfg.save();
                self.theme = Theme::resolve(pref);
                self.theme.apply_window_chrome(self.hwnd);
                self.invalidate();
            }
            UiAction::SetTextRenderMode(mode) => {
                self.cfg.text_render_mode = mode;
                self.cfg.save();
                self.invalidate();
            }
            UiAction::SetFontPreference(pref) => {
                self.cfg.font_preference = pref;
                self.cfg.save();
                self.text_engine.set_font_preference(pref);
                self.invalidate();
            }
            UiAction::SetPollInterval(ms) => {
                self.cfg.sensor_poll_ms = ms;
                self.cfg.save();
                self.hw.send(HwCommand::SetPollIntervalMs(ms));
                self.invalidate();
            }
            UiAction::ToggleAutomationMaster => {
                self.cfg.automation.enabled = !self.cfg.automation.enabled;
                self.cfg.save();
                self.invalidate();
            }
            UiAction::ToggleAcConnectRule => {
                self.cfg.automation.on_ac_connected.enabled =
                    !self.cfg.automation.on_ac_connected.enabled;
                self.cfg.save();
                self.invalidate();
            }
            UiAction::CycleAcConnectPowerMode => {
                self.cfg.automation.on_ac_connected.power_mode =
                    cycle_opt_mode(self.cfg.automation.on_ac_connected.power_mode);
                self.cfg.save();
                self.invalidate();
            }
            UiAction::CycleAcConnectRefreshRate => {
                let rates = self
                    .snap
                    .display
                    .as_ref()
                    .map(|d| d.supported_hz.clone())
                    .unwrap_or_else(|| vec![60, 240]);
                self.cfg.automation.on_ac_connected.refresh_rate_hz =
                    cycle_opt_hz(self.cfg.automation.on_ac_connected.refresh_rate_hz, &rates);
                self.cfg.save();
                self.invalidate();
            }
            UiAction::ToggleAcDisconnectRule => {
                self.cfg.automation.on_ac_disconnected.enabled =
                    !self.cfg.automation.on_ac_disconnected.enabled;
                self.cfg.save();
                self.invalidate();
            }
            UiAction::CycleAcDisconnectPowerMode => {
                self.cfg.automation.on_ac_disconnected.power_mode =
                    cycle_opt_mode(self.cfg.automation.on_ac_disconnected.power_mode);
                self.cfg.save();
                self.invalidate();
            }
            UiAction::CycleAcDisconnectRefreshRate => {
                let rates = self
                    .snap
                    .display
                    .as_ref()
                    .map(|d| d.supported_hz.clone())
                    .unwrap_or_else(|| vec![60, 240]);
                self.cfg.automation.on_ac_disconnected.refresh_rate_hz =
                    cycle_opt_hz(self.cfg.automation.on_ac_disconnected.refresh_rate_hz, &rates);
                self.cfg.save();
                self.invalidate();
            }
            UiAction::ImportFromLlt => {
                let ok = self.cfg.import_from_legacy_llt();
                self.cfg.save();
                let msg = if ok {
                    "已从旧版 Lenovo Legion Toolkit 导入配置"
                } else {
                    "未找到旧版 LLT 配置文件"
                };
                self.snap.last_toast = Some((msg.into(), std::time::Instant::now()));
                self.arm_toast_timer();
                self.invalidate();
            }
            UiAction::OpenGithub => {
                let _ = Command::new("cmd")
                    .args(["/C", "start", "", "https://github.com/HanKuCha/LegionKit"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn();
            }
        }
    }

    fn arm_toast_timer(&self) {
        unsafe {
            let _ = KillTimer(self.hwnd, TOAST_CLEAR_TIMER);
            SetTimer(self.hwnd, TOAST_CLEAR_TIMER, 4400, None);
        }
    }

    fn handle_tray_cmd(&mut self, cmd: u32) -> Option<TrayDeferred> {
        match cmd {
            CMD_SHOW_HIDE => {
                if self.visible {
                    Some(TrayDeferred::Hide)
                } else {
                    Some(TrayDeferred::Show)
                }
            }
            CMD_MODE_QUIET => {
                self.execute_action(UiAction::SetPowerMode(PowerMode::Quiet));
                None
            }
            CMD_MODE_BALANCE => {
                self.execute_action(UiAction::SetPowerMode(PowerMode::Balance));
                None
            }
            CMD_MODE_PERF => {
                self.execute_action(UiAction::SetPowerMode(PowerMode::Performance));
                None
            }
            CMD_MODE_CUSTOM => {
                self.execute_action(UiAction::SetPowerMode(PowerMode::Custom));
                None
            }
            CMD_BAT_CONSERVATION => {
                self.execute_action(UiAction::SetBatteryMode(BatteryMode::Conservation));
                None
            }
            CMD_BAT_NORMAL => {
                self.execute_action(UiAction::SetBatteryMode(BatteryMode::Normal));
                None
            }
            CMD_BAT_RAPID => {
                self.execute_action(UiAction::SetBatteryMode(BatteryMode::RapidCharge));
                None
            }
            CMD_FAN_FULL => {
                self.execute_action(UiAction::ToggleFanFullSpeed);
                None
            }
            CMD_KILL_GPU => {
                self.execute_action(UiAction::KillGpuProcesses);
                None
            }
            CMD_RESTART_GPU => {
                self.execute_action(UiAction::RestartGpu);
                None
            }
            CMD_EXIT => Some(TrayDeferred::Exit),
            c if c >= CMD_REFRESH_BASE && c < CMD_REFRESH_BASE + 500 => {
                let hz = c - CMD_REFRESH_BASE;
                self.execute_action(UiAction::SetRefreshRate(hz));
                None
            }
            _ => None,
        }
    }
}

enum TrayDeferred {
    Show,
    Hide,
    Exit,
}

fn cycle_opt_mode(cur: Option<PowerMode>) -> Option<PowerMode> {
    match cur {
        None => Some(PowerMode::Quiet),
        Some(PowerMode::Quiet) => Some(PowerMode::Balance),
        Some(PowerMode::Balance) => Some(PowerMode::Performance),
        Some(PowerMode::Performance) => Some(PowerMode::Custom),
        Some(PowerMode::Custom) => None,
    }
}

fn cycle_opt_hz(cur: Option<u32>, rates: &[u32]) -> Option<u32> {
    if rates.is_empty() {
        return None;
    }
    match cur {
        None => Some(rates[0]),
        Some(h) => {
            if let Some(pos) = rates.iter().position(|&r| r == h) {
                if pos + 1 < rates.len() {
                    Some(rates[pos + 1])
                } else {
                    None
                }
            } else {
                Some(rates[0])
            }
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Check dynamic TaskbarCreated message first
    let is_taskbar_recreated = APP.with(|c| {
        c.try_borrow()
            .ok()
            .and_then(|b| b.as_ref().map(|st| st.wm_taskbar_created != 0 && msg == st.wm_taskbar_created))
            .unwrap_or(false)
    });
    if is_taskbar_recreated {
        APP.with(|c| {
            if let Ok(mut b) = c.try_borrow_mut() {
                if let Some(st) = b.as_mut() {
                    if let Some(tray) = &mut st.tray {
                        tray.re_add();
                    }
                }
            }
        });
        return LRESULT(0);
    }

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            APP.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        st.paint();
                    }
                }
            });
            LRESULT(0)
        }
        WM_PRINTCLIENT => {
            let hdc = HDC(wparam.0 as *mut _);
            if !hdc.is_invalid() {
                APP.with(|c| {
                    if let Ok(mut b) = c.try_borrow_mut() {
                        if let Some(st) = b.as_mut() {
                            st.paint_to_hdc(hdc);
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_SIZE => {
            let kind = wparam.0 as u32;
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            let mut should_hide = false;
            APP.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        if kind == SIZE_MINIMIZED && st.cfg.minimize_to_tray {
                            should_hide = true;
                            return;
                        }
                        if w > 0 && h > 0 {
                            let mut wr = RECT::default();
                            if GetWindowRect(hwnd, &mut wr).is_ok() {
                                let scale = (st.dpi / 96.0).max(1.0);
                                st.cfg.window_width =
                                    (((wr.right - wr.left) as f32) / scale).round() as i32;
                                st.cfg.window_height =
                                    (((wr.bottom - wr.top) as f32) / scale).round() as i32;
                            }
                            st.invalidate();
                        }
                    }
                }
            });
            if should_hide {
                hide_main_window();
            }
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let mmi = lparam.0 as *mut MINMAXINFO;
            if !mmi.is_null() {
                let scale = APP
                    .with(|c| {
                        c.try_borrow()
                            .ok()
                            .and_then(|b| b.as_ref().map(|s| s.dpi / 96.0))
                    })
                    .unwrap_or_else(|| (GetDpiForSystem().max(96) as f32) / 96.0);
                (*mmi).ptMinTrackSize.x = (860.0 * scale).round() as i32;
                (*mmi).ptMinTrackSize.y = (600.0 * scale).round() as i32;
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as f32;
            APP.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        st.dpi = new_dpi;
                        if let Some(rt) = &st.rt {
                            rt.SetDpi(new_dpi, new_dpi);
                        }
                        st.invalidate();
                    }
                }
            });
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            let chrome = APP.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        if st.cfg.theme == ThemePreference::System {
                            st.theme = Theme::resolve(ThemePreference::System);
                            st.invalidate();
                            return Some(st.theme);
                        }
                    }
                }
                None
            });
            if let Some(theme) = chrome {
                theme.apply_window_chrome(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            APP.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        let scale = st.dpi / 96.0;
                        st.mouse_x = px / scale;
                        st.mouse_y = py / scale;
                        if st.active_drag.is_some() {
                            if st.apply_drag(st.mouse_x, st.mouse_y) {
                                st.invalidate();
                            }
                            return;
                        }
                        let new_hover = st
                            .hits
                            .iter()
                            .rev()
                            .find(|h| h.rect.contains(st.mouse_x, st.mouse_y))
                            .map(|h| h.id)
                            .unwrap_or(0);
                        if new_hover != st.hovered_id {
                            st.hovered_id = new_hover;
                            st.invalidate();
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let ht = (lparam.0 & 0xFFFF) as u32;
            if ht == 1 {
                let over_btn = APP.with(|c| {
                    c.try_borrow()
                        .ok()
                        .and_then(|b| b.as_ref().map(|st| st.hovered_id != 0))
                        .unwrap_or(false)
                });
                let cur = if over_btn { IDC_HAND } else { IDC_ARROW };
                if let Ok(hc) = LoadCursorW(None, cur) {
                    windows::Win32::UI::WindowsAndMessaging::SetCursor(hc);
                    return LRESULT(1);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONDOWN => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut need_capture = false;
            APP.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        let scale = st.dpi / 96.0;
                        let mx = px / scale;
                        let my = py / scale;
                        st.mouse_x = mx;
                        st.mouse_y = my;
                        let hit = st
                            .hits
                            .iter()
                            .rev()
                            .find(|h| h.rect.contains(mx, my))
                            .cloned();
                        if let Some(h) = hit {
                            if let Some(drag) = h.drag {
                                st.active_drag = Some(drag);
                                need_capture = true;
                                if st.apply_drag(mx, my) {
                                    st.invalidate();
                                }
                            } else if let Some(act) = h.action {
                                st.execute_action(act);
                            }
                        }
                    }
                }
            });
            if need_capture {
                SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let mut need_release = false;
            APP.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        if st.active_drag.take().is_some() {
                            need_release = true;
                            st.cfg.save();
                            st.invalidate();
                        }
                    }
                }
            });
            if need_release {
                let _ = ReleaseCapture();
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32;
            APP.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        let (_, win_h) = st.client_dip_size();
                        let max_s = (st.content_height - win_h).max(0.0);
                        let next = (st.scroll_y - (delta / 120.0) * 52.0).clamp(0.0, max_s);
                        if (next - st.scroll_y).abs() > 0.5 {
                            st.scroll_y = next;
                            st.invalidate();
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TOAST_CLEAR_TIMER => {
            let _ = KillTimer(hwnd, TOAST_CLEAR_TIMER);
            APP.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        st.invalidate();
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_HW_EVENT => {
            let mut new_icon_to_apply: Option<HICON> = None;
            let mut old_icon_to_destroy: Option<HICON> = None;
            APP.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        let events: Vec<HwEvent> = st
                            .event_queue
                            .lock()
                            .map(|mut q| q.drain(..).collect())
                            .unwrap_or_default();
                        let mut need_paint = false;
                        let mut need_toast_timer = false;
                        for ev in events {
                            match ev {
                                HwEvent::SnapshotUpdated => {
                                    let fresh = st.hw.snapshot();
                                    if fresh.last_toast.as_ref().map(|t| t.1)
                                        != st.snap.last_toast.as_ref().map(|t| t.1)
                                    {
                                        need_toast_timer = true;
                                    }
                                    st.snap = fresh;
                                    if let Some(tray) = &mut st.tray {
                                        tray.update(&st.snap);
                                    }
                                    need_paint = true;
                                }
                                HwEvent::PowerModeChanged(mode) => {
                                    let new_icon = create_mode_icon(mode);
                                    if !new_icon.is_invalid() {
                                        if !st.window_icon.is_invalid() {
                                            old_icon_to_destroy = Some(st.window_icon);
                                        }
                                        st.window_icon = new_icon;
                                        new_icon_to_apply = Some(new_icon);
                                    }
                                }
                                HwEvent::OsdMessage(title, val) => {
                                    if st.cfg.show_osd {
                                        if let Some(osd) = &st.osd {
                                            osd.show(&title, &val);
                                        }
                                    }
                                }
                            }
                        }
                        if need_toast_timer {
                            st.arm_toast_timer();
                        }
                        if need_paint {
                            st.invalidate();
                        }
                    }
                }
            });
            if let Some(ic) = new_icon_to_apply {
                SendMessageW(
                    hwnd,
                    WM_SETICON,
                    WPARAM(ICON_SMALL as usize),
                    LPARAM(ic.0 as isize),
                );
            }
            if let Some(old) = old_icon_to_destroy {
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(old);
            }
            LRESULT(0)
        }
        WM_APP_THERMAL_WMI => {
            let mode = PowerMode::from_wmi_raw(wparam.0 as i32);
            APP.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        if st.snap.power_mode != mode {
                            let plan = st.cfg.mapped_power_plan(mode);
                            st.hw.send(HwCommand::ExternalPowerModeChanged(mode, plan));
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_SHOW_EXISTING => {
            show_main_window();
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            if wparam.0 as u32 == PBT_APMPOWERSTATUSCHANGE {
                APP.with(|c| {
                    if let Ok(mut b) = c.try_borrow_mut() {
                        if let Some(st) = b.as_mut() {
                            if let Some(msg_txt) = st
                                .automation
                                .on_power_status_broadcast(&st.cfg, &st.hw)
                            {
                                if st.cfg.show_osd {
                                    if let Some(osd) = &st.osd {
                                        osd.show("LegionKit", &msg_txt);
                                    }
                                }
                            }
                            if st.visible {
                                st.hw.send(HwCommand::RefreshSensors);
                            }
                        }
                    }
                });
            }
            LRESULT(1)
        }
        WM_TRAY_CALLBACK => {
            let mouse_msg = (lparam.0 & 0xFFFF) as u32;
            if mouse_msg == WM_LBUTTONUP {
                let vis = APP.with(|c| {
                    c.try_borrow()
                        .ok()
                        .and_then(|b| b.as_ref().map(|st| st.visible))
                        .unwrap_or(false)
                });
                if vis {
                    hide_main_window();
                } else {
                    show_main_window();
                }
            } else if mouse_msg == WM_RBUTTONUP {
                // Take tray out briefly so TrackPopupMenu never holds RefCell borrow during nested Win32 dispatch!
                let menu_ctx = APP.with(|c| {
                    if let Ok(mut b) = c.try_borrow_mut() {
                        if let Some(st) = b.as_mut() {
                            if let Some(tray) = st.tray.take() {
                                return Some((tray, st.snap.clone(), st.visible));
                            }
                        }
                    }
                    None
                });
                if let Some((tray, snap, vis)) = menu_ctx {
                    let chosen = tray.show_context_menu(&snap, vis);
                    let deferred = APP.with(|c| {
                        if let Ok(mut b) = c.try_borrow_mut() {
                            if let Some(st) = b.as_mut() {
                                st.tray = Some(tray);
                                if let Some(cmd) = chosen {
                                    return st.handle_tray_cmd(cmd);
                                }
                            }
                        }
                        None
                    });
                    match deferred {
                        Some(TrayDeferred::Show) => show_main_window(),
                        Some(TrayDeferred::Hide) => hide_main_window(),
                        Some(TrayDeferred::Exit) => {
                            let _ = DestroyWindow(hwnd);
                        }
                        None => {}
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let hide_instead = APP.with(|c| {
                c.try_borrow()
                    .ok()
                    .and_then(|b| b.as_ref().map(|st| st.cfg.minimize_on_close))
                    .unwrap_or(false)
            });
            if hide_instead {
                hide_main_window();
            } else {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
