use crate::config::{FontPreference, TextRenderMode, ThemePreference};
use crate::hardware::energy_drv::{AlwaysOnUsbMode, BatteryMode, WhiteKbBacklight};
use crate::hardware::godmode::{FanCurveSpec, StepperParam, MIN_FAN_CURVE};
use crate::hardware::{HybridMode, PowerMode};
use crate::ui::text::{TextDrawCmd, TextStyle};
use crate::ui::theme::{rgb, rgba, Theme};
use std::cell::RefCell;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavTab {
    Dashboard,
    Custom,
    Battery,
    Automation,
    About,
}

#[derive(Debug, Clone, PartialEq)]
pub enum UiAction {
    SelectTab(NavTab),
    SetPowerMode(PowerMode),
    ToggleAiMode,
    SetHybridMode(HybridMode),
    SetBatteryMode(BatteryMode),
    SetAlwaysOnUsb(AlwaysOnUsbMode),
    ToggleOverDrive,
    ToggleTouchpad,
    ToggleWinKey,
    ToggleFnLock,
    ToggleFlipToStart,
    ToggleInstantBootAc,
    ToggleInstantBootUsbPd,
    SetWhiteKb(WhiteKbBacklight),
    SetRefreshRate(u32),
    ToggleHdr,
    ToggleFanFullSpeed,
    ApplyGodMode,
    ResetGodModeDefaults,
    SetFanCurvePreset(u8), // 0=quiet, 1=balanced, 2=aggressive
    KillGpuProcesses,
    RestartGpu,
    SetPowerPlan(String),
    TogglePowerPlanMapping,
    ToggleAutorun,
    ToggleMinimizeOnClose,
    ToggleShowOsd,
    SetTheme(ThemePreference),
    SetTextRenderMode(TextRenderMode),
    SetFontPreference(FontPreference),
    SetPollInterval(u64),
    ToggleAutomationMaster,
    ToggleAcConnectRule,
    CycleAcConnectPowerMode,
    CycleAcConnectRefreshRate,
    ToggleAcDisconnectRule,
    CycleAcDisconnectPowerMode,
    CycleAcDisconnectRefreshRate,
    ImportFromLlt,
    OpenGithub,
}

#[derive(Debug, Clone)]
pub enum DragTarget {
    GodModeSlider {
        key: String,
        track_x: f32,
        track_w: f32,
    },
    FanPoint {
        index: usize,
        plot_y: f32,
        plot_h: f32,
    },
}

#[derive(Debug, Clone)]
pub struct HitRegion {
    pub id: u32,
    pub rect: Rect,
    pub action: Option<UiAction>,
    pub drag: Option<DragTarget>,
}

#[derive(Debug, Clone, Copy)]
pub struct TextFormats {
    pub h1: TextStyle,
    pub h2: TextStyle,
    pub body: TextStyle,
    pub body_semi: TextStyle,
    pub body_center: TextStyle,
    pub body_right: TextStyle,
    pub small: TextStyle,
    pub small_right: TextStyle,
    pub small_center: TextStyle,
    pub metric_lg: TextStyle,
    #[allow(dead_code)]
    pub metric_md: TextStyle,
    pub wrap_body: TextStyle,
}

impl TextFormats {
    pub const fn default_styles() -> Self {
        Self {
            h1: TextStyle::H1,
            h2: TextStyle::H2,
            body: TextStyle::Body,
            body_semi: TextStyle::BodySemi,
            body_center: TextStyle::BodyCenter,
            body_right: TextStyle::BodyRight,
            small: TextStyle::Small,
            small_right: TextStyle::SmallRight,
            small_center: TextStyle::SmallCenter,
            metric_lg: TextStyle::MetricLg,
            metric_md: TextStyle::MetricMd,
            wrap_body: TextStyle::WrapBody,
        }
    }
}

pub struct UiCtx<'a> {
    pub rt: &'a ID2D1RenderTarget,
    pub brush: &'a ID2D1SolidColorBrush,
    pub fmt: TextFormats,
    pub theme: Theme,
    pub mouse_x: f32,
    pub mouse_y: f32,
    pub hits: &'a mut Vec<HitRegion>,
    pub texts: RefCell<&'a mut Vec<TextDrawCmd>>,
    pub next_id: u32,
    pub clip_rect: Rect,
    pub clip_min_y: f32,
    pub clip_max_y: f32,
    pub has_noto_sans: bool,
}

impl<'a> UiCtx<'a> {
    pub fn alloc_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    pub fn is_hovered(&self, rect: Rect) -> bool {
        self.mouse_y >= self.clip_min_y
            && self.mouse_y <= self.clip_max_y
            && rect.contains(self.mouse_x, self.mouse_y)
    }

    pub fn register_click(&mut self, rect: Rect, action: UiAction) -> bool {
        let id = self.alloc_id();
        let hovered = self.is_hovered(rect);
        if rect.y + rect.h >= self.clip_min_y && rect.y <= self.clip_max_y {
            self.hits.push(HitRegion {
                id,
                rect,
                action: Some(action),
                drag: None,
            });
        }
        hovered
    }

    pub fn register_drag(&mut self, rect: Rect, drag: DragTarget) -> bool {
        let id = self.alloc_id();
        let hovered = self.is_hovered(rect);
        if rect.y + rect.h >= self.clip_min_y && rect.y <= self.clip_max_y {
            self.hits.push(HitRegion {
                id,
                rect,
                action: None,
                drag: Some(drag),
            });
        }
        hovered
    }

    pub fn fill_rect(&self, rect: Rect, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&color);
            self.rt.FillRectangle(&rect.d2d(), self.brush);
        }
    }

    pub fn fill_rrect(&self, rect: Rect, radius: f32, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&color);
            let rr = D2D1_ROUNDED_RECT {
                rect: rect.d2d(),
                radiusX: radius,
                radiusY: radius,
            };
            self.rt.FillRoundedRectangle(&rr, self.brush);
        }
    }

    pub fn stroke_rrect(&self, rect: Rect, radius: f32, width: f32, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&color);
            let rr = D2D1_ROUNDED_RECT {
                rect: rect.d2d(),
                radiusX: radius,
                radiusY: radius,
            };
            self.rt.DrawRoundedRectangle(&rr, self.brush, width, None);
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, r: f32, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&color);
            let ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: r,
                radiusY: r,
            };
            self.rt.FillEllipse(&ell, self.brush);
        }
    }

    #[allow(dead_code)]
    pub fn stroke_circle(&self, cx: f32, cy: f32, r: f32, width: f32, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&color);
            let ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: r,
                radiusY: r,
            };
            self.rt.DrawEllipse(&ell, self.brush, width, None);
        }
    }

    pub fn draw_line(&self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&color);
            self.rt.DrawLine(
                D2D_POINT_2F { x: x1, y: y1 },
                D2D_POINT_2F { x: x2, y: y2 },
                self.brush,
                width,
                None,
            );
        }
    }

    pub fn draw_text(&self, text: &str, rect: Rect, style: &TextStyle, color: D2D1_COLOR_F) {
        if text.is_empty() || rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        // Fast vertical cull against current clip viewport
        if rect.y + rect.h < self.clip_rect.y || rect.y > self.clip_rect.y + self.clip_rect.h {
            return;
        }
        self.texts.borrow_mut().push(TextDrawCmd {
            text: text.to_string(),
            x: rect.x,
            y: rect.y,
            w: rect.w,
            h: rect.h,
            clip_x: self.clip_rect.x,
            clip_y: self.clip_rect.y,
            clip_w: self.clip_rect.w,
            clip_h: self.clip_rect.h,
            style: *style,
            color,
        });
    }

    pub fn draw_card(&self, rect: Rect) {
        self.fill_rrect(rect, 10.0, self.theme.card);
        self.stroke_rrect(rect, 10.0, 1.0, self.theme.border);
    }

    pub fn draw_badge(&self, rect: Rect, text: &str, color: D2D1_COLOR_F) {
        let soft = D2D1_COLOR_F {
            r: color.r,
            g: color.g,
            b: color.b,
            a: 0.16,
        };
        self.fill_rrect(rect, rect.h * 0.5, soft);
        self.draw_text(text, rect, &self.fmt.small_center, color);
    }

    pub fn draw_button(
        &mut self,
        rect: Rect,
        label: &str,
        style: ButtonStyle,
        action: UiAction,
    ) {
        let hovered = self.register_click(rect, action);
        let (bg, border, fg) = match style {
            ButtonStyle::Primary => (
                if hovered {
                    rgba(56, 189, 248, 0.92)
                } else {
                    self.theme.accent
                },
                self.theme.accent,
                rgb(12, 16, 24),
            ),
            ButtonStyle::Danger => (
                if hovered {
                    rgba(244, 63, 94, 0.28)
                } else {
                    rgba(244, 63, 94, 0.16)
                },
                rgba(244, 63, 94, 0.45),
                self.theme.danger,
            ),
            ButtonStyle::Secondary => (
                if hovered {
                    self.theme.hover
                } else {
                    self.theme.card_alt
                },
                self.theme.border,
                self.theme.text,
            ),
        };
        self.fill_rrect(rect, 7.0, bg);
        self.stroke_rrect(rect, 7.0, 1.0, border);
        self.draw_text(label, rect, &self.fmt.body_center, fg);
    }

    pub fn draw_toggle_row(
        &mut self,
        rect: Rect,
        title: &str,
        subtitle: &str,
        checked: bool,
        action: UiAction,
    ) {
        let hovered = self.register_click(rect, action);
        if hovered {
            self.fill_rrect(rect, 7.0, self.theme.hover);
        }
        let text_w = rect.w - 64.0;
        if subtitle.is_empty() {
            self.draw_text(
                title,
                Rect::new(rect.x + 8.0, rect.y, text_w, rect.h),
                &self.fmt.body,
                self.theme.text,
            );
        } else {
            self.draw_text(
                title,
                Rect::new(rect.x + 8.0, rect.y + 4.0, text_w, 20.0),
                &self.fmt.body,
                self.theme.text,
            );
            self.draw_text(
                subtitle,
                Rect::new(rect.x + 8.0, rect.y + 23.0, text_w, 18.0),
                &self.fmt.small,
                self.theme.text_sub,
            );
        }

        // Toggle switch pill on right
        let sw_w = 42.0;
        let sw_h = 22.0;
        let sw_x = rect.x + rect.w - sw_w - 8.0;
        let sw_y = rect.y + (rect.h - sw_h) * 0.5;
        let sw_rect = Rect::new(sw_x, sw_y, sw_w, sw_h);
        self.fill_rrect(
            sw_rect,
            sw_h * 0.5,
            if checked {
                self.theme.accent
            } else {
                self.theme.track
            },
        );
        let knob_x = if checked {
            sw_x + sw_w - sw_h * 0.5
        } else {
            sw_x + sw_h * 0.5
        };
        let knob_col = if checked && self.theme.is_dark {
            rgb(15, 23, 42)
        } else {
            rgb(255, 255, 255)
        };
        self.fill_circle(knob_x, sw_y + sw_h * 0.5, 7.5, knob_col);
    }

    pub fn draw_pill_group(
        &mut self,
        rect: Rect,
        items: &[(&str, bool, Option<D2D1_COLOR_F>, UiAction)],
    ) {
        if items.is_empty() {
            return;
        }
        self.fill_rrect(rect, 8.0, self.theme.card_alt);
        self.stroke_rrect(rect, 8.0, 1.0, self.theme.border);

        let pad = 3.0;
        let gap = 3.0;
        let n = items.len() as f32;
        let item_w = (rect.w - pad * 2.0 - gap * (n - 1.0)) / n;
        let item_h = rect.h - pad * 2.0;

        for (i, (label, active, custom_accent, action)) in items.iter().enumerate() {
            let ix = rect.x + pad + (i as f32) * (item_w + gap);
            let ir = Rect::new(ix, rect.y + pad, item_w, item_h);
            let hovered = self.register_click(ir, action.clone());

            let accent = custom_accent.unwrap_or(self.theme.accent);
            if *active {
                let bg = D2D1_COLOR_F {
                    r: accent.r,
                    g: accent.g,
                    b: accent.b,
                    a: if self.theme.is_dark { 0.24 } else { 0.18 },
                };
                self.fill_rrect(ir, 6.0, bg);
                self.stroke_rrect(
                    ir,
                    6.0,
                    1.2,
                    D2D1_COLOR_F {
                        r: accent.r,
                        g: accent.g,
                        b: accent.b,
                        a: 0.72,
                    },
                );
                let fg = if !self.theme.is_dark && accent.r > 0.85 && accent.g > 0.85 && accent.b > 0.85 {
                    self.theme.text
                } else {
                    accent
                };
                self.draw_text(label, ir, &self.fmt.body_center, fg);
            } else {
                if hovered {
                    self.fill_rrect(ir, 6.0, self.theme.hover);
                }
                self.draw_text(label, ir, &self.fmt.body_center, self.theme.text_sub);
            }
        }
    }

    pub fn draw_progress_bar(&self, rect: Rect, ratio: f32, color: D2D1_COLOR_F) {
        let r = rect.h * 0.5;
        self.fill_rrect(rect, r, self.theme.track);
        let fill_w = (rect.w * ratio.clamp(0.0, 1.0)).max(if ratio > 0.01 { rect.h } else { 0.0 });
        if fill_w > 0.0 {
            self.fill_rrect(Rect::new(rect.x, rect.y, fill_w, rect.h), r, color);
        }
    }

    pub fn draw_sparkline(&self, rect: Rect, values: &[f32], max_val: f32, color: D2D1_COLOR_F) {
        self.fill_rrect(rect, 6.0, self.theme.card_alt);
        if values.len() < 2 {
            return;
        }
        let pad_x = 6.0;
        let pad_y = 6.0;
        let w = (rect.w - pad_x * 2.0).max(1.0);
        let h = (rect.h - pad_y * 2.0).max(1.0);
        let step_x = w / (values.len() - 1) as f32;

        // Faint horizontal mid guideline
        self.draw_line(
            rect.x + pad_x,
            rect.y + pad_y + h * 0.5,
            rect.x + rect.w - pad_x,
            rect.y + pad_y + h * 0.5,
            1.0,
            self.theme.border,
        );

        let mut prev_x = rect.x + pad_x;
        let mut prev_y = rect.y + pad_y + h * (1.0 - (values[0] / max_val).clamp(0.0, 1.0));
        for (i, &v) in values.iter().enumerate().skip(1) {
            let nx = rect.x + pad_x + (i as f32) * step_x;
            let ny = rect.y + pad_y + h * (1.0 - (v / max_val).clamp(0.0, 1.0));
            self.draw_line(prev_x, prev_y, nx, ny, 2.0, color);
            prev_x = nx;
            prev_y = ny;
        }
        self.fill_circle(prev_x, prev_y, 3.0, color);
    }

    pub fn draw_stepper_slider(&mut self, rect: Rect, param: &StepperParam, cur_val: i32) {
        let mut temp = param.clone();
        temp.value = temp.clamp_snap(cur_val);
        let norm = temp.normalized();

        // Header line: label on left, current value badge on right
        self.draw_text(
            &param.label,
            Rect::new(rect.x, rect.y, rect.w - 110.0, 20.0),
            &self.fmt.body,
            self.theme.text,
        );
        let val_text = format!("{} {}", temp.value, param.unit);
        self.draw_text(
            &val_text,
            Rect::new(rect.x + rect.w - 105.0, rect.y, 105.0, 20.0),
            &self.fmt.body_right,
            if param.is_gpu {
                self.theme.purple
            } else {
                self.theme.accent
            },
        );

        // Track
        let track_x = rect.x + 6.0;
        let track_w = (rect.w - 12.0).max(20.0);
        let track_y = rect.y + 30.0;
        let hit_rect = Rect::new(track_x - 8.0, track_y - 12.0, track_w + 16.0, 26.0);
        let hovered = self.register_drag(
            hit_rect,
            DragTarget::GodModeSlider {
                key: param.key.clone(),
                track_x,
                track_w,
            },
        );

        let accent = if param.is_gpu {
            self.theme.purple
        } else {
            self.theme.accent
        };

        self.fill_rrect(Rect::new(track_x, track_y - 2.5, track_w, 5.0), 2.5, self.theme.track);
        self.fill_rrect(
            Rect::new(track_x, track_y - 2.5, track_w * norm, 5.0),
            2.5,
            accent,
        );

        // Default marker tick
        let mut def_param = param.clone();
        def_param.value = def_param.clamp_snap(param.default_value);
        let def_x = track_x + track_w * def_param.normalized();
        self.draw_line(def_x, track_y - 6.0, def_x, track_y + 6.0, 1.5, self.theme.text_muted);

        // Handle thumb
        let knob_x = track_x + track_w * norm;
        let radius = if hovered { 8.5 } else { 7.0 };
        self.fill_circle(knob_x, track_y, radius, accent);
        self.fill_circle(knob_x, track_y, radius * 0.45, rgb(255, 255, 255));

        // Min / Default / Max sub-labels
        let sub_y = rect.y + 40.0;
        self.draw_text(
            &format!("{}{}", param.min, param.unit),
            Rect::new(rect.x, sub_y, 70.0, 16.0),
            &self.fmt.small,
            self.theme.text_muted,
        );
        self.draw_text(
            &format!("默认 {}{}", param.default_value, param.unit),
            Rect::new(rect.x + rect.w * 0.5 - 55.0, sub_y, 110.0, 16.0),
            &self.fmt.small_center,
            self.theme.text_muted,
        );
        self.draw_text(
            &format!("{}{}", param.max, param.unit),
            Rect::new(rect.x + rect.w - 70.0, sub_y, 70.0, 16.0),
            &self.fmt.small_right,
            self.theme.text_muted,
        );
    }

    pub fn draw_fan_curve_editor(
        &mut self,
        rect: Rect,
        points: &[u16; 10],
        spec: &FanCurveSpec,
        full_speed: bool,
    ) {
        self.fill_rrect(rect, 8.0, self.theme.card_alt);
        self.stroke_rrect(rect, 8.0, 1.0, self.theme.border);

        let pad_l = 52.0;
        let pad_r = 18.0;
        let pad_t = 18.0;
        let pad_b = 30.0;
        let plot_x = rect.x + pad_l;
        let plot_y = rect.y + pad_t;
        let plot_w = (rect.w - pad_l - pad_r).max(60.0);
        let plot_h = (rect.h - pad_t - pad_b).max(60.0);

        // Horizontal RPM grid lines (levels 0, 2, 4, 6, 8, 10)
        for lvl in [0u16, 2, 4, 6, 8, 10] {
            let y = plot_y + plot_h * (1.0 - (lvl as f32) / 10.0);
            self.draw_line(plot_x, y, plot_x + plot_w, y, 1.0, self.theme.border);
            let rpm = if lvl == 0 {
                0
            } else {
                spec.speeds_rpm[(lvl as usize - 1).min(9)]
            };
            self.draw_text(
                &format!("{rpm}"),
                Rect::new(rect.x + 4.0, y - 8.0, pad_l - 10.0, 16.0),
                &self.fmt.small_right,
                self.theme.text_muted,
            );
        }

        // Compute 10 X positions
        let mut coords = [(0.0f32, 0.0f32); 10];
        for i in 0..10 {
            let px = plot_x + (i as f32) * (plot_w / 9.0);
            let val = if full_speed { 10 } else { points[i].clamp(1, 10) };
            let py = plot_y + plot_h * (1.0 - (val as f32) / 10.0);
            coords[i] = (px, py);

            // Vertical dashed-feel guideline + X-axis temp label
            self.draw_line(px, plot_y, px, plot_y + plot_h, 1.0, rgba(148, 163, 184, 0.08));
            let t_label = if spec.cpu_temps[i] > 0 {
                format!("{}°", spec.cpu_temps[i])
            } else {
                format!("P{}", i + 1)
            };
            self.draw_text(
                &t_label,
                Rect::new(px - 18.0, plot_y + plot_h + 6.0, 36.0, 18.0),
                &self.fmt.small_center,
                self.theme.text_sub,
            );

            // Minimum safe boundary dot
            let min_y = plot_y + plot_h * (1.0 - (MIN_FAN_CURVE[i] as f32) / 10.0);
            self.fill_circle(px, min_y, 2.0, rgba(245, 158, 11, 0.45));
        }

        let curve_col = if full_speed {
            self.theme.danger
        } else {
            self.theme.accent
        };

        // Curve segments
        for i in 0..9 {
            self.draw_line(
                coords[i].0,
                coords[i].1,
                coords[i + 1].0,
                coords[i + 1].1,
                2.4,
                curve_col,
            );
        }

        // Interactive draggable nodes
        for i in 0..10 {
            let (px, py) = coords[i];
            let hit = Rect::new(px - 14.0, plot_y - 4.0, 28.0, plot_h + 8.0);
            let hovered = if !full_speed {
                self.register_drag(
                    hit,
                    DragTarget::FanPoint {
                        index: i,
                        plot_y,
                        plot_h,
                    },
                )
            } else {
                false
            };

            let r = if hovered { 7.5 } else { 5.5 };
            self.fill_circle(px, py, r, curve_col);
            self.fill_circle(px, py, r * 0.45, rgb(255, 255, 255));

            if hovered {
                let lvl = points[i].clamp(1, 10) as usize;
                let rpm = spec.speeds_rpm[(lvl - 1).min(9)];
                let tip = format!("档位 {lvl} ({rpm} RPM)");
                let tip_w = 114.0;
                let tip_x = (px - tip_w * 0.5).clamp(plot_x, plot_x + plot_w - tip_w);
                let tip_y = (py - 28.0).max(plot_y);
                let tr = Rect::new(tip_x, tip_y, tip_w, 22.0);
                self.fill_rrect(tr, 5.0, self.theme.card);
                self.stroke_rrect(tr, 5.0, 1.0, curve_col);
                self.draw_text(&tip, tr, &self.fmt.small_center, self.theme.text);
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum ButtonStyle {
    Primary,
    Secondary,
    Danger,
}

pub fn temp_color(temp: i32, theme: &Theme) -> D2D1_COLOR_F {
    if temp >= 85 {
        theme.danger
    } else if temp >= 70 {
        theme.warning
    } else {
        theme.success
    }
}

pub fn mode_color(mode: PowerMode) -> D2D1_COLOR_F {
    let (r, g, b) = mode.accent_rgb();
    rgb(r, g, b)
}
