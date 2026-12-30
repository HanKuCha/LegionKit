use std::sync::Mutex;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    InvalidateRect, SelectObject, SetBkMode, SetTextColor, DT_CENTER, DT_SINGLELINE, DT_VCENTER,
    FW_NORMAL, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetSystemMetrics, KillTimer, RegisterClassW,
    SetLayeredWindowAttributes, SetTimer, SetWindowPos, ShowWindow, HWND_TOPMOST, LWA_ALPHA,
    SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WM_DESTROY,
    WM_ERASEBKGND, WM_PAINT, WM_TIMER,
};

const OSD_TIMER_ID: usize = 7001;
const OSD_WIDTH: i32 = 300;
const OSD_HEIGHT: i32 = 58;

static OSD_TEXT: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));

/// Ultra-lightweight native Win32 OSD popup at BottomCenter.
/// Uses 0% CPU when hidden and never steals focus from games or apps.
pub struct OsdOverlay {
    hwnd: HWND,
}

impl OsdOverlay {
    pub fn new() -> Option<Self> {
        unsafe {
            let hinst = GetModuleHandleW(None).ok()?;
            let cls: Vec<u16> = "LegionKitOsdClass\0".encode_utf16().collect();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(osd_wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT
                    | WS_EX_LAYERED,
                PCWSTR(cls.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                OSD_WIDTH,
                OSD_HEIGHT,
                None,
                None,
                hinst,
                None,
            )
            .ok()?;

            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 232, LWA_ALPHA);
            // Windows 11 rounded corners (DWMWCP_ROUND = 2)
            let round: u32 = 2;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &round as *const u32 as *const _,
                4,
            );
            Some(Self { hwnd })
        }
    }

    pub fn show(&self, title: &str, value: &str) {
        if let Ok(mut g) = OSD_TEXT.lock() {
            *g = (title.to_string(), value.to_string());
        }
        unsafe {
            let sw = GetSystemMetrics(SM_CXSCREEN);
            let sh = GetSystemMetrics(SM_CYSCREEN);
            let x = (sw - OSD_WIDTH) / 2;
            let y = sh - OSD_HEIGHT - 96;
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                x,
                y,
                OSD_WIDTH,
                OSD_HEIGHT,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(self.hwnd, None, true);
            let _ = KillTimer(self.hwnd, OSD_TIMER_ID);
            SetTimer(self.hwnd, OSD_TIMER_ID, 1800, None);
        }
    }
}

unsafe extern "system" fn osd_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER if wparam.0 == OSD_TIMER_ID => {
            let _ = KillTimer(hwnd, OSD_TIMER_ID);
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let rc = RECT {
                left: 0,
                top: 0,
                right: OSD_WIDTH,
                bottom: OSD_HEIGHT,
            };
            let bg = CreateSolidBrush(COLORREF(0x0022_1C1A)); // Dark slate RGB(26, 28, 34)
            FillRect(hdc, &rc, bg);
            let _ = DeleteObject(bg);

            // Subtle cyan top accent bar
            let bar_rc = RECT {
                left: 0,
                top: 0,
                right: OSD_WIDTH,
                bottom: 3,
            };
            let bar_br = CreateSolidBrush(COLORREF(0x00F8_BD38)); // RGB(56, 189, 248)
            FillRect(hdc, &bar_rc, bar_br);
            let _ = DeleteObject(bar_br);

            let (title, value) = OSD_TEXT.lock().map(|g| g.clone()).unwrap_or_default();
            let text = if title.is_empty() {
                value
            } else {
                format!("{title}  ·  {value}")
            };
            if !text.is_empty() {
                let mut wide: Vec<u16> = text.encode_utf16().collect();

                let font_name: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
                let hfont = CreateFontW(
                    -16,
                    0,
                    0,
                    0,
                    FW_NORMAL.0 as i32,
                    0,
                    0,
                    0,
                    1,
                    0,
                    0,
                    4, // ANTIALIASED_QUALITY: avoids ClearType color fringes on layered OSD
                    0,
                    PCWSTR(font_name.as_ptr()),
                );
                let old = SelectObject(hdc, hfont);
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, COLORREF(0x00F8_F4F0));
                let mut text_rc = RECT {
                    left: 12,
                    top: 4,
                    right: OSD_WIDTH - 12,
                    bottom: OSD_HEIGHT,
                };
                DrawTextW(
                    hdc,
                    &mut wide,
                    &mut text_rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                SelectObject(hdc, old);
                let _ = DeleteObject(hfont);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
