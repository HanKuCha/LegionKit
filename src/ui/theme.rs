use crate::config::ThemePreference;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub is_dark: bool,
    pub bg: D2D1_COLOR_F,
    pub sidebar: D2D1_COLOR_F,
    pub card: D2D1_COLOR_F,
    pub card_alt: D2D1_COLOR_F,
    pub hover: D2D1_COLOR_F,
    pub border: D2D1_COLOR_F,
    pub text: D2D1_COLOR_F,
    pub text_sub: D2D1_COLOR_F,
    pub text_muted: D2D1_COLOR_F,
    pub accent: D2D1_COLOR_F,
    pub accent_soft: D2D1_COLOR_F,
    pub success: D2D1_COLOR_F,
    pub warning: D2D1_COLOR_F,
    pub danger: D2D1_COLOR_F,
    pub purple: D2D1_COLOR_F,
    pub track: D2D1_COLOR_F,
    pub caption_colorref: COLORREF,
}

#[inline]
pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (r as f32) / 255.0,
        g: (g as f32) / 255.0,
        b: (b as f32) / 255.0,
        a,
    }
}

#[inline]
pub const fn rgb(r: u8, g: u8, b: u8) -> D2D1_COLOR_F {
    rgba(r, g, b, 1.0)
}

impl Theme {
    pub fn resolve(pref: ThemePreference) -> Self {
        let dark = match pref {
            ThemePreference::Dark => true,
            ThemePreference::Light => false,
            ThemePreference::System => is_system_dark_mode(),
        };
        if dark {
            Self::dark()
        } else {
            Self::light()
        }
    }

    pub fn dark() -> Self {
        Self {
            is_dark: true,
            bg: rgb(20, 22, 27),
            sidebar: rgb(24, 27, 34),
            card: rgb(30, 34, 43),
            card_alt: rgb(36, 41, 52),
            hover: rgb(44, 50, 64),
            border: rgba(148, 163, 184, 0.14),
            text: rgb(241, 245, 249),
            text_sub: rgb(148, 163, 184),
            text_muted: rgb(100, 116, 139),
            accent: rgb(56, 189, 248),
            accent_soft: rgba(56, 189, 248, 0.16),
            success: rgb(34, 197, 94),
            warning: rgb(245, 158, 11),
            danger: rgb(244, 63, 94),
            purple: rgb(168, 85, 247),
            track: rgb(51, 60, 76),
            caption_colorref: COLORREF(0x001B_1614), // BGR for RGB(20, 22, 27)
        }
    }

    pub fn light() -> Self {
        Self {
            is_dark: false,
            bg: rgb(244, 246, 250),
            sidebar: rgb(235, 239, 246),
            card: rgb(255, 255, 255),
            card_alt: rgb(248, 250, 252),
            hover: rgb(226, 232, 240),
            border: rgba(15, 23, 42, 0.10),
            text: rgb(15, 23, 42),
            text_sub: rgb(71, 85, 105),
            text_muted: rgb(100, 116, 139),
            accent: rgb(2, 132, 199),
            accent_soft: rgba(2, 132, 199, 0.12),
            success: rgb(22, 163, 74),
            warning: rgb(217, 119, 6),
            danger: rgb(225, 29, 72),
            purple: rgb(147, 51, 234),
            track: rgb(203, 213, 225),
            caption_colorref: COLORREF(0x00FA_F6F4), // BGR for RGB(244, 246, 250)
        }
    }

    pub fn apply_window_chrome(&self, hwnd: HWND) {
        unsafe {
            let dark_val: i32 = if self.is_dark { 1 } else { 0 };
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark_val as *const i32 as *const _,
                4,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_CAPTION_COLOR,
                &self.caption_colorref.0 as *const u32 as *const _,
                4,
            );
            let round: u32 = 2; // DWMWCP_ROUND
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &round as *const u32 as *const _,
                4,
            );
            let border: u32 = if self.is_dark { 0x0034_2B24 } else { 0x00DC_D5CE };
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                &border as *const u32 as *const _,
                4,
            );
        }
    }
}

pub fn is_system_dark_mode() -> bool {
    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let value: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
    let mut data: u32 = 0;
    let mut size: u32 = 4;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    if rc.is_ok() {
        data == 0
    } else {
        true
    }
}
