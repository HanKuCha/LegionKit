use crate::config::{AppConfig, FontPreference, TextRenderMode, ThemePreference};
use crate::hardware::energy_drv::{AlwaysOnUsbMode, BatteryMode, WhiteKbBacklight};
use crate::hardware::nvapi::GpuPowerState;
use crate::hardware::{HardwareSnapshot, HybridMode, PowerMode};
use crate::ui::theme::{rgb, rgba};
use crate::ui::widgets::{mode_color, temp_color, ButtonStyle, NavTab, Rect, UiAction, UiCtx};

pub const SIDEBAR_W: f32 = 186.0;

pub fn render_sidebar(
    ui: &mut UiCtx<'_>,
    win_h: f32,
    active_tab: NavTab,
    snap: &HardwareSnapshot,
    mem_mb: f32,
) {
    ui.clip_min_y = 0.0;
    ui.clip_max_y = win_h;

    ui.fill_rect(Rect::new(0.0, 0.0, SIDEBAR_W, win_h), ui.theme.sidebar);
    ui.draw_line(SIDEBAR_W, 0.0, SIDEBAR_W, win_h, 1.0, ui.theme.border);

    // Brand Header
    let m_col = mode_color(snap.power_mode);
    ui.fill_rrect(Rect::new(16.0, 18.0, 32.0, 32.0), 8.0, rgb(18, 22, 30));
    ui.stroke_rrect(Rect::new(16.0, 18.0, 32.0, 32.0), 8.0, 1.4, m_col);
    // Crisp geometric 'Y' emblem inside sidebar icon
    ui.draw_line(24.0, 26.0, 32.0, 35.0, 2.4, m_col);
    ui.draw_line(40.0, 26.0, 32.0, 35.0, 2.4, m_col);
    ui.draw_line(32.0, 35.0, 32.0, 44.0, 2.4, m_col);

    ui.draw_text(
        "LegionKit",
        Rect::new(56.0, 16.0, 120.0, 20.0),
        &ui.fmt.h2,
        ui.theme.text,
    );
    let model_tag = if snap.machine.system_family.is_empty() {
        "Rust Native".to_string()
    } else {
        snap.machine
            .system_family
            .replace("Legion ", "")
    };
    ui.draw_text(
        &model_tag,
        Rect::new(56.0, 35.0, 122.0, 16.0),
        &ui.fmt.small,
        ui.theme.text_sub,
    );

    // Navigation Tabs
    let tabs = [
        (NavTab::Dashboard, "仪表盘", "性能 · 传感器 · 快捷"),
        (NavTab::Custom, "自定义性能", "功耗墙 · 温度 · 风扇"),
        (NavTab::Battery, "电池与供电", "健康 · 养护 · 电源计划"),
        (NavTab::Automation, "自动化与设置", "插拔规则 · 独显休眠"),
        (NavTab::About, "设备与关于", "硬件信息 · 轻量化"),
    ];

    let mut y = 72.0;
    for (tab, title, sub) in tabs {
        let r = Rect::new(10.0, y, SIDEBAR_W - 20.0, 46.0);
        let active = active_tab == tab;
        let hovered = ui.register_click(r, UiAction::SelectTab(tab));

        if active {
            ui.fill_rrect(r, 8.0, ui.theme.accent_soft);
            ui.fill_rrect(
                Rect::new(r.x + 2.0, r.y + 10.0, 3.0, r.h - 20.0),
                1.5,
                ui.theme.accent,
            );
        } else if hovered {
            ui.fill_rrect(r, 8.0, ui.theme.hover);
        }

        ui.draw_text(
            title,
            Rect::new(r.x + 14.0, r.y + 6.0, r.w - 18.0, 19.0),
            if active { &ui.fmt.body_semi } else { &ui.fmt.body },
            if active { ui.theme.accent } else { ui.theme.text },
        );
        ui.draw_text(
            sub,
            Rect::new(r.x + 14.0, r.y + 25.0, r.w - 18.0, 15.0),
            &ui.fmt.small,
            ui.theme.text_muted,
        );
        y += 52.0;
    }

    // Bottom live status card inside sidebar
    let foot = Rect::new(12.0, win_h - 86.0, SIDEBAR_W - 24.0, 74.0);
    ui.fill_rrect(foot, 9.0, ui.theme.card);
    ui.stroke_rrect(foot, 9.0, 1.0, ui.theme.border);

    ui.fill_circle(foot.x + 14.0, foot.y + 18.0, 4.5, m_col);
    ui.draw_text(
        &format!("{}模式", snap.power_mode.label()),
        Rect::new(foot.x + 24.0, foot.y + 8.0, foot.w - 30.0, 20.0),
        &ui.fmt.body_semi,
        ui.theme.text,
    );
    let ac_str = if snap.battery.ac_online { "AC 供电" } else { "电池供电" };
    ui.draw_text(
        &format!("{} · {}%", ac_str, snap.battery.percent),
        Rect::new(foot.x + 12.0, foot.y + 30.0, foot.w - 20.0, 17.0),
        &ui.fmt.small,
        ui.theme.text_sub,
    );
    ui.draw_text(
        &format!("内存占用 {:.1} MB", mem_mb),
        Rect::new(foot.x + 12.0, foot.y + 49.0, foot.w - 20.0, 17.0),
        &ui.fmt.small,
        ui.theme.text_muted,
    );
}

/// Renders the active content tab and returns the total scrollable content height.
pub fn render_content(
    ui: &mut UiCtx<'_>,
    viewport: Rect,
    scroll_y: f32,
    tab: NavTab,
    snap: &HardwareSnapshot,
    cfg: &AppConfig,
    mem_mb: f32,
) -> f32 {
    ui.clip_min_y = viewport.y;
    ui.clip_max_y = viewport.y + viewport.h;

    let pad = 20.0;
    let x = viewport.x + pad;
    let w = (viewport.w - pad * 2.0).max(320.0);
    let start_y = viewport.y + pad - scroll_y;

    let end_y = match tab {
        NavTab::Dashboard => render_dashboard(ui, x, start_y, w, snap),
        NavTab::Custom => render_custom(ui, x, start_y, w, snap, cfg),
        NavTab::Battery => render_battery(ui, x, start_y, w, snap, cfg),
        NavTab::Automation => render_automation(ui, x, start_y, w, snap, cfg),
        NavTab::About => render_about(ui, x, start_y, w, snap, mem_mb),
    };

    (end_y - start_y) + pad * 2.0
}

fn render_dashboard(
    ui: &mut UiCtx<'_>,
    x: f32,
    mut y: f32,
    w: f32,
    snap: &HardwareSnapshot,
) -> f32 {
    // Header
    ui.draw_text("仪表盘", Rect::new(x, y, 200.0, 28.0), &ui.fmt.h1, ui.theme.text);
    let subtitle = if !snap.machine.system_family.is_empty() {
        format!(
            "{} · BIOS {} · {}",
            snap.machine.system_family,
            snap.machine.bios_version,
            if !snap.battery.ac_online {
                "电池模式"
            } else if snap.ac_low_wattage {
                "已接通低功率电源 (PD)"
            } else {
                "已接通原装电源"
            }
        )
    } else {
        "硬件状态实时监控与快捷控制".into()
    };
    ui.draw_text(
        &subtitle,
        Rect::new(x, y + 28.0, w, 18.0),
        &ui.fmt.small,
        ui.theme.text_sub,
    );
    y += 58.0;

    // 1. Live Sensor Cards (CPU + GPU side-by-side)
    let gap = 14.0;
    let half_w = (w - gap) * 0.5;
    let sensor_h = 166.0;

    // CPU Card
    let cpu_r = Rect::new(x, y, half_w, sensor_h);
    ui.draw_card(cpu_r);
    let s = &snap.sensors;
    ui.draw_text(
        "处理器 (CPU)",
        Rect::new(cpu_r.x + 16.0, cpu_r.y + 12.0, 160.0, 20.0),
        &ui.fmt.h2,
        ui.theme.text,
    );
    let cpu_fan_txt = if s.cpu_fan_rpm >= 0 {
        format!("风扇 {} RPM", s.cpu_fan_rpm)
    } else {
        "风扇 --".into()
    };
    ui.draw_badge(
        Rect::new(cpu_r.x + cpu_r.w - 118.0, cpu_r.y + 12.0, 102.0, 22.0),
        &cpu_fan_txt,
        ui.theme.accent,
    );

    let cpu_t_str = if s.cpu_temp > 0 {
        format!("{}°C", s.cpu_temp)
    } else {
        "--°C".into()
    };
    let cpu_t_col = if s.cpu_temp > 0 {
        temp_color(s.cpu_temp, &ui.theme)
    } else {
        ui.theme.text_sub
    };
    ui.draw_text(
        &cpu_t_str,
        Rect::new(cpu_r.x + 16.0, cpu_r.y + 40.0, 110.0, 34.0),
        &ui.fmt.metric_lg,
        cpu_t_col,
    );

    let cpu_u_str = if s.cpu_usage >= 0 {
        format!("占用 {}%", s.cpu_usage)
    } else {
        "占用 --".into()
    };
    let cpu_clk_str = if s.cpu_clock_mhz > 0 {
        format!("{:.2} GHz", s.cpu_clock_mhz as f32 / 1000.0)
    } else {
        "-- GHz".into()
    };
    ui.draw_text(
        &cpu_u_str,
        Rect::new(cpu_r.x + 126.0, cpu_r.y + 44.0, 110.0, 18.0),
        &ui.fmt.body_semi,
        ui.theme.text,
    );
    ui.draw_text(
        &cpu_clk_str,
        Rect::new(cpu_r.x + 126.0, cpu_r.y + 62.0, 110.0, 16.0),
        &ui.fmt.small,
        ui.theme.text_sub,
    );

    ui.draw_sparkline(
        Rect::new(cpu_r.x + 16.0, cpu_r.y + 88.0, cpu_r.w - 32.0, 62.0),
        &snap.cpu_temp_history,
        100.0,
        ui.theme.accent,
    );

    // GPU Card
    let gpu_r = Rect::new(x + half_w + gap, y, half_w, sensor_h);
    ui.draw_card(gpu_r);
    ui.draw_text(
        "独立显卡 (GPU)",
        Rect::new(gpu_r.x + 16.0, gpu_r.y + 12.0, 145.0, 20.0),
        &ui.fmt.h2,
        ui.theme.text,
    );
    let gpu_fan_txt = if s.gpu_fan_rpm >= 0 {
        format!("风扇 {} RPM", s.gpu_fan_rpm)
    } else {
        "风扇 --".into()
    };
    ui.draw_badge(
        Rect::new(gpu_r.x + gpu_r.w - 118.0, gpu_r.y + 12.0, 102.0, 22.0),
        &gpu_fan_txt,
        ui.theme.purple,
    );

    let gpu_sleeping = s.gpu.state == GpuPowerState::PoweredOff;
    let gpu_t_str = if gpu_sleeping {
        "休眠".into()
    } else if s.gpu_temp > 0 {
        format!("{}°C", s.gpu_temp)
    } else {
        "--°C".into()
    };
    let gpu_t_col = if gpu_sleeping {
        ui.theme.success
    } else if s.gpu_temp > 0 {
        temp_color(s.gpu_temp, &ui.theme)
    } else {
        ui.theme.text_sub
    };
    ui.draw_text(
        &gpu_t_str,
        Rect::new(gpu_r.x + 16.0, gpu_r.y + 40.0, 110.0, 34.0),
        &ui.fmt.metric_lg,
        gpu_t_col,
    );

    let gpu_l1 = if gpu_sleeping {
        "0 W · 深度省电".into()
    } else if s.gpu.power_watts >= 0.0 {
        format!("占用 {}% · {:.1} W", s.gpu.utilization.max(0), s.gpu.power_watts)
    } else if s.gpu.utilization >= 0 {
        format!("占用 {}% · {}", s.gpu.utilization, s.gpu.pstate)
    } else {
        format!("状态 {}", s.gpu.pstate)
    };
    let gpu_l2 = if gpu_sleeping {
        "未唤醒独立显卡".into()
    } else if s.gpu.core_clock_mhz > 0 {
        format!("{} MHz · {} · {} 进程", s.gpu.core_clock_mhz, s.gpu.pstate, s.gpu.active_processes.len())
    } else {
        format!("活跃进程：{}", s.gpu.active_processes.len())
    };
    ui.draw_text(
        &gpu_l1,
        Rect::new(gpu_r.x + 126.0, gpu_r.y + 44.0, gpu_r.w - 140.0, 18.0),
        &ui.fmt.body_semi,
        ui.theme.text,
    );
    ui.draw_text(
        &gpu_l2,
        Rect::new(gpu_r.x + 126.0, gpu_r.y + 62.0, gpu_r.w - 140.0, 16.0),
        &ui.fmt.small,
        ui.theme.text_sub,
    );

    ui.draw_sparkline(
        Rect::new(gpu_r.x + 16.0, gpu_r.y + 88.0, gpu_r.w - 32.0, 62.0),
        &snap.gpu_temp_history,
        95.0,
        ui.theme.purple,
    );

    y += sensor_h + 14.0;

    // 2. Power Mode Card
    let pm_h = 104.0;
    let pm_r = Rect::new(x, y, w, pm_h);
    ui.draw_card(pm_r);
    ui.draw_text(
        "性能模式 (Fn+Q 同步)",
        Rect::new(pm_r.x + 16.0, pm_r.y + 12.0, 220.0, 22.0),
        &ui.fmt.h2,
        ui.theme.text,
    );

    // Quick Fan Full Speed button + AI Engine toggle badge on right
    ui.draw_button(
        Rect::new(pm_r.x + pm_r.w - 128.0, pm_r.y + 10.0, 112.0, 28.0),
        if snap.fan_full_speed { "风扇全速：开" } else { "风扇全速：关" },
        if snap.fan_full_speed { ButtonStyle::Danger } else { ButtonStyle::Secondary },
        UiAction::ToggleFanFullSpeed,
    );
    if snap.supports_ai_mode && snap.power_mode == PowerMode::Balance {
        ui.draw_button(
            Rect::new(pm_r.x + pm_r.w - 248.0, pm_r.y + 10.0, 112.0, 28.0),
            if snap.ai_mode_enabled { "AI 调优：开" } else { "AI 调优：关" },
            if snap.ai_mode_enabled { ButtonStyle::Primary } else { ButtonStyle::Secondary },
            UiAction::ToggleAiMode,
        );
    }

    let mut pm_items = vec![
        ("安静", snap.power_mode == PowerMode::Quiet, Some(mode_color(PowerMode::Quiet)), UiAction::SetPowerMode(PowerMode::Quiet)),
        ("均衡", snap.power_mode == PowerMode::Balance, Some(mode_color(PowerMode::Balance)), UiAction::SetPowerMode(PowerMode::Balance)),
        ("野兽", snap.power_mode == PowerMode::Performance, Some(mode_color(PowerMode::Performance)), UiAction::SetPowerMode(PowerMode::Performance)),
    ];
    if snap.supports_godmode {
        pm_items.push((
            "自定义",
            snap.power_mode == PowerMode::Custom,
            Some(mode_color(PowerMode::Custom)),
            UiAction::SetPowerMode(PowerMode::Custom),
        ));
    }
    ui.draw_pill_group(Rect::new(pm_r.x + 16.0, pm_r.y + 46.0, pm_r.w - 32.0, 42.0), &pm_items);
    y += pm_h + 14.0;

    // 3. Two-Column Control Grid: Left = GPU & Display, Right = Battery & Peripherals
    let left_h = 304.0;
    let right_h = 304.0;

    // Left Card: Graphics & Display
    let gd_r = Rect::new(x, y, half_w, left_h);
    ui.draw_card(gd_r);
    let mut ly = gd_r.y + 12.0;
    ui.draw_text("显卡与屏幕", Rect::new(gd_r.x + 16.0, ly, 160.0, 22.0), &ui.fmt.h2, ui.theme.text);
    if snap.pending_reboot_for_gpu {
        ui.draw_badge(
            Rect::new(gd_r.x + gd_r.w - 110.0, ly, 94.0, 20.0),
            "需重启生效",
            ui.theme.warning,
        );
    }
    ly += 30.0;

    if snap.supports_gsync || snap.supports_igpu_mode {
        ui.draw_text("显卡工作模式", Rect::new(gd_r.x + 16.0, ly, 140.0, 18.0), &ui.fmt.small, ui.theme.text_sub);
        ly += 20.0;
        let gpu_modes = [
            ("混合", snap.hybrid_mode == HybridMode::On, None, UiAction::SetHybridMode(HybridMode::On)),
            ("纯核显", snap.hybrid_mode == HybridMode::OnIGPUOnly, Some(ui.theme.success), UiAction::SetHybridMode(HybridMode::OnIGPUOnly)),
            ("自动", snap.hybrid_mode == HybridMode::OnAuto, None, UiAction::SetHybridMode(HybridMode::OnAuto)),
            ("独显直连", snap.hybrid_mode == HybridMode::Off, Some(ui.theme.purple), UiAction::SetHybridMode(HybridMode::Off)),
        ];
        ui.draw_pill_group(Rect::new(gd_r.x + 16.0, ly, gd_r.w - 32.0, 34.0), &gpu_modes);
        ly += 44.0;
    }

    // Refresh Rate
    if let Some(disp) = &snap.display {
        ui.draw_text(
            &format!("{} ({}×{} @ {}Hz)", disp.friendly_name, disp.width, disp.height, disp.current_hz),
            Rect::new(gd_r.x + 16.0, ly, gd_r.w - 32.0, 18.0),
            &ui.fmt.small,
            ui.theme.text_sub,
        );
        ly += 20.0;
        if !disp.supported_hz.is_empty() {
            let compact = disp.supported_hz.len() > 4;
            let labels: Vec<String> = disp
                .supported_hz
                .iter()
                .map(|h| if compact { format!("{h}") } else { format!("{h} Hz") })
                .collect();
            let items: Vec<(&str, bool, Option<windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F>, UiAction)> =
                disp.supported_hz
                    .iter()
                    .zip(labels.iter())
                    .map(|(&hz, lbl)| (lbl.as_str(), disp.current_hz == hz, None, UiAction::SetRefreshRate(hz)))
                    .collect();
            ui.draw_pill_group(Rect::new(gd_r.x + 16.0, ly, gd_r.w - 32.0, 34.0), &items);
            ly += 42.0;
        }
    }

    if snap.supports_overdrive {
        ui.draw_toggle_row(
            Rect::new(gd_r.x + 8.0, ly, gd_r.w - 16.0, 34.0),
            "屏幕 OverDrive 响应加速",
            "",
            snap.overdrive,
            UiAction::ToggleOverDrive,
        );
        ly += 36.0;
    }

    if let Some(disp) = &snap.display {
        if disp.hdr_supported {
            ui.draw_toggle_row(
                Rect::new(gd_r.x + 8.0, ly, gd_r.w - 16.0, 34.0),
                "Windows HDR 显示",
                "",
                disp.hdr_enabled,
                UiAction::ToggleHdr,
            );
            ly += 36.0;
        }
    }

    // Quick Kill dGPU Apps button at bottom of GPU card
    let btn_y = (gd_r.y + gd_r.h - 42.0).max(ly + 2.0);
    let half_btn = (gd_r.w - 40.0) * 0.5;
    ui.draw_button(
        Rect::new(gd_r.x + 16.0, btn_y, half_btn, 30.0),
        "强制休眠独显",
        ButtonStyle::Danger,
        UiAction::KillGpuProcesses,
    );
    ui.draw_button(
        Rect::new(gd_r.x + 24.0 + half_btn, btn_y, half_btn, 30.0),
        "重启独显",
        ButtonStyle::Secondary,
        UiAction::RestartGpu,
    );

    // Right Card: Battery & Peripherals
    let bp_r = Rect::new(x + half_w + gap, y, half_w, right_h);
    ui.draw_card(bp_r);
    let mut ry = bp_r.y + 12.0;
    ui.draw_text("电池与外设开关", Rect::new(bp_r.x + 16.0, ry, 180.0, 22.0), &ui.fmt.h2, ui.theme.text);
    let bat_badge = if let Some(t) = snap.battery.temperature_c {
        format!("{}% · {:.1}°C", snap.battery.percent, t)
    } else {
        format!("{}%", snap.battery.percent)
    };
    ui.draw_badge(
        Rect::new(bp_r.x + bp_r.w - 114.0, ry, 98.0, 22.0),
        &bat_badge,
        ui.theme.success,
    );
    ry += 30.0;

    if snap.supports_energy_drv {
        ui.draw_text("电池充电策略", Rect::new(bp_r.x + 16.0, ry, 140.0, 18.0), &ui.fmt.small, ui.theme.text_sub);
        ry += 20.0;
        let bat_modes = [
            ("养护模式", snap.battery_mode == BatteryMode::Conservation, Some(ui.theme.success), UiAction::SetBatteryMode(BatteryMode::Conservation)),
            ("常规充电", snap.battery_mode == BatteryMode::Normal, None, UiAction::SetBatteryMode(BatteryMode::Normal)),
            ("快速充电", snap.battery_mode == BatteryMode::RapidCharge, Some(ui.theme.warning), UiAction::SetBatteryMode(BatteryMode::RapidCharge)),
        ];
        ui.draw_pill_group(Rect::new(bp_r.x + 16.0, ry, bp_r.w - 32.0, 34.0), &bat_modes);
        ry += 44.0;
    }

    if snap.supports_white_kb {
        ui.draw_text("键盘背光", Rect::new(bp_r.x + 16.0, ry, 120.0, 18.0), &ui.fmt.small, ui.theme.text_sub);
        ry += 20.0;
        let kb_modes = [
            ("关闭", snap.white_kb == WhiteKbBacklight::Off, None, UiAction::SetWhiteKb(WhiteKbBacklight::Off)),
            ("低亮", snap.white_kb == WhiteKbBacklight::Low, None, UiAction::SetWhiteKb(WhiteKbBacklight::Low)),
            ("高亮", snap.white_kb == WhiteKbBacklight::High, Some(ui.theme.warning), UiAction::SetWhiteKb(WhiteKbBacklight::High)),
        ];
        ui.draw_pill_group(Rect::new(bp_r.x + 16.0, ry, bp_r.w - 32.0, 32.0), &kb_modes);
        ry += 40.0;
    }

    if snap.supports_touchpad {
        ui.draw_toggle_row(
            Rect::new(bp_r.x + 8.0, ry, bp_r.w - 16.0, 32.0),
            "锁定触摸板",
            "",
            snap.touchpad_locked,
            UiAction::ToggleTouchpad,
        );
        ry += 32.0;
    }
    if snap.supports_winkey {
        ui.draw_toggle_row(
            Rect::new(bp_r.x + 8.0, ry, bp_r.w - 16.0, 32.0),
            "禁用 Windows 键",
            "",
            snap.winkey_disabled,
            UiAction::ToggleWinKey,
        );
        ry += 32.0;
    }
    if snap.supports_energy_drv {
        ui.draw_toggle_row(
            Rect::new(bp_r.x + 8.0, ry, bp_r.w - 16.0, 32.0),
            "Fn 功能键锁定",
            "",
            snap.fn_lock,
            UiAction::ToggleFnLock,
        );
        ry += 32.0;
    }
    if snap.supports_flip_to_start {
        ui.draw_toggle_row(
            Rect::new(bp_r.x + 8.0, ry, bp_r.w - 16.0, 32.0),
            "开盖自动开机",
            "",
            snap.flip_to_start,
            UiAction::ToggleFlipToStart,
        );
    }

    y + left_h.max(right_h)
}

fn render_custom(
    ui: &mut UiCtx<'_>,
    x: f32,
    mut y: f32,
    w: f32,
    snap: &HardwareSnapshot,
    cfg: &AppConfig,
) -> f32 {
    let preset = cfg.active_preset();

    ui.draw_text("自定义性能 (GodMode)", Rect::new(x, y, 280.0, 28.0), &ui.fmt.h1, ui.theme.text);
    ui.draw_text(
        &format!("当前预设：{} · 拖动滑块或风扇节点后点击「立即应用」生效", preset.name),
        Rect::new(x, y + 28.0, w - 260.0, 18.0),
        &ui.fmt.small,
        ui.theme.text_sub,
    );

    ui.draw_button(
        Rect::new(x + w - 234.0, y + 6.0, 96.0, 32.0),
        "恢复默认",
        ButtonStyle::Secondary,
        UiAction::ResetGodModeDefaults,
    );
    ui.draw_button(
        Rect::new(x + w - 130.0, y + 6.0, 130.0, 32.0),
        "立即应用配置",
        ButtonStyle::Primary,
        UiAction::ApplyGodMode,
    );
    y += 60.0;

    if !snap.godmode_caps.supported {
        let r = Rect::new(x, y, w, 90.0);
        ui.draw_card(r);
        ui.draw_text(
            "未检测到自定义性能 WMI 接口 (LENOVO_CAPABILITY_DATA_01)",
            Rect::new(r.x + 20.0, r.y + 32.0, r.w - 40.0, 24.0),
            &ui.fmt.body,
            ui.theme.text_sub,
        );
        return y + 90.0;
    }

    // Fan Curve Editor Card (Top for easy access)
    let fan_h = 258.0;
    let fan_r = Rect::new(x, y, w, fan_h);
    ui.draw_card(fan_r);
    ui.draw_text(
        "10 段自定义风扇曲线",
        Rect::new(fan_r.x + 16.0, fan_r.y + 12.0, 200.0, 22.0),
        &ui.fmt.h2,
        ui.theme.text,
    );

    // Quick curve presets + Full Speed button
    ui.draw_button(
        Rect::new(fan_r.x + fan_r.w - 350.0, fan_r.y + 10.0, 74.0, 26.0),
        "静音",
        ButtonStyle::Secondary,
        UiAction::SetFanCurvePreset(0),
    );
    ui.draw_button(
        Rect::new(fan_r.x + fan_r.w - 270.0, fan_r.y + 10.0, 74.0, 26.0),
        "均衡",
        ButtonStyle::Secondary,
        UiAction::SetFanCurvePreset(1),
    );
    ui.draw_button(
        Rect::new(fan_r.x + fan_r.w - 190.0, fan_r.y + 10.0, 74.0, 26.0),
        "狂暴",
        ButtonStyle::Secondary,
        UiAction::SetFanCurvePreset(2),
    );
    ui.draw_button(
        Rect::new(fan_r.x + fan_r.w - 108.0, fan_r.y + 10.0, 92.0, 26.0),
        if preset.fan_full_speed { "全速：开" } else { "全速：关" },
        if preset.fan_full_speed { ButtonStyle::Danger } else { ButtonStyle::Secondary },
        UiAction::ToggleFanFullSpeed,
    );

    ui.draw_fan_curve_editor(
        Rect::new(fan_r.x + 16.0, fan_r.y + 46.0, fan_r.w - 32.0, fan_h - 62.0),
        &preset.fan_table,
        &snap.godmode_caps.fan_spec,
        preset.fan_full_speed,
    );
    y += fan_h + 14.0;

    // CPU & GPU Power/Temp Sliders side-by-side
    let cpu_params: Vec<_> = snap.godmode_caps.params.iter().filter(|p| !p.is_gpu).collect();
    let gpu_params: Vec<_> = snap.godmode_caps.params.iter().filter(|p| p.is_gpu).collect();

    let gap = 14.0;
    let half_w = (w - gap) * 0.5;
    let row_h = 62.0;
    let rows = cpu_params.len().max(gpu_params.len()).max(1);
    let card_h = 52.0 + (rows as f32) * row_h;

    let cpu_card = Rect::new(x, y, half_w, card_h);
    ui.draw_card(cpu_card);
    ui.draw_text("CPU 功耗与温度墙", Rect::new(cpu_card.x + 16.0, cpu_card.y + 12.0, 200.0, 22.0), &ui.fmt.h2, ui.theme.accent);
    let mut cy = cpu_card.y + 44.0;
    for p in &cpu_params {
        let val = preset.values.get(&p.key).copied().unwrap_or(p.value);
        ui.draw_stepper_slider(Rect::new(cpu_card.x + 16.0, cy, cpu_card.w - 32.0, 56.0), p, val);
        cy += row_h;
    }

    let gpu_card = Rect::new(x + half_w + gap, y, half_w, card_h);
    ui.draw_card(gpu_card);
    ui.draw_text("GPU 功耗与温度墙", Rect::new(gpu_card.x + 16.0, gpu_card.y + 12.0, 200.0, 22.0), &ui.fmt.h2, ui.theme.purple);
    let mut gy = gpu_card.y + 44.0;
    for p in &gpu_params {
        let val = preset.values.get(&p.key).copied().unwrap_or(p.value);
        ui.draw_stepper_slider(Rect::new(gpu_card.x + 16.0, gy, gpu_card.w - 32.0, 56.0), p, val);
        gy += row_h;
    }

    y + card_h
}

fn render_battery(
    ui: &mut UiCtx<'_>,
    x: f32,
    mut y: f32,
    w: f32,
    snap: &HardwareSnapshot,
    cfg: &AppConfig,
) -> f32 {
    ui.draw_text("电池与供电管理", Rect::new(x, y, 240.0, 28.0), &ui.fmt.h1, ui.theme.text);
    ui.draw_text(
        "实时充放电功率、电池健康度、供电策略与 Windows 电源计划",
        Rect::new(x, y + 28.0, w, 18.0),
        &ui.fmt.small,
        ui.theme.text_sub,
    );
    y += 58.0;

    // 1. Battery Telemetry Overview Card
    let b = &snap.battery;
    let ov_h = 152.0;
    let ov_r = Rect::new(x, y, w, ov_h);
    ui.draw_card(ov_r);

    let rate = b.rate_watts();
    let status_txt = if !b.ac_online {
        format!("电池放电中 · {:.1} W", rate.abs())
    } else if rate > 0.5 {
        format!("正在充电 · +{:.1} W", rate)
    } else if snap.battery_mode == BatteryMode::Conservation {
        "已接电源 · 养护限充保护中".into()
    } else {
        "已接电源 · 保持电量".into()
    };

    ui.draw_text(
        &format!("{}%", b.percent),
        Rect::new(ov_r.x + 20.0, ov_r.y + 14.0, 100.0, 36.0),
        &ui.fmt.metric_lg,
        if b.percent <= 20 && !b.ac_online { ui.theme.danger } else { ui.theme.success },
    );
    ui.draw_text(
        &status_txt,
        Rect::new(ov_r.x + 112.0, ov_r.y + 22.0, 280.0, 22.0),
        &ui.fmt.h2,
        ui.theme.text,
    );

    ui.draw_progress_bar(
        Rect::new(ov_r.x + 20.0, ov_r.y + 58.0, ov_r.w - 40.0, 8.0),
        b.percent as f32 / 100.0,
        if b.percent <= 20 { ui.theme.danger } else { ui.theme.success },
    );

    // 4-column metric strip
    let cols = [
        ("电池健康度", format!("{:.1}%", b.health_percent())),
        (
            "满充 / 设计容量",
            format!(
                "{:.1} / {:.1} Wh",
                b.full_charge_mwh as f32 / 1000.0,
                b.design_capacity_mwh as f32 / 1000.0
            ),
        ),
        (
            "电池温度 / 电压",
            format!(
                "{} · {:.2} V",
                b.temperature_c
                    .map(|t| format!("{t:.1}°C"))
                    .unwrap_or_else(|| "--".into()),
                b.voltage_mv as f32 / 1000.0
            ),
        ),
        (
            "循环次数 / 生产日期",
            format!(
                "{} 次 · {}",
                b.cycle_count,
                b.manufacture_date.as_deref().unwrap_or("--")
            ),
        ),
    ];
    let col_w = (ov_r.w - 40.0) / 4.0;
    for (i, (lbl, val)) in cols.iter().enumerate() {
        let cx = ov_r.x + 20.0 + (i as f32) * col_w;
        ui.draw_text(lbl, Rect::new(cx, ov_r.y + 80.0, col_w - 8.0, 20.0), &ui.fmt.small, ui.theme.text_muted);
        ui.draw_text(val, Rect::new(cx, ov_r.y + 104.0, col_w - 8.0, 24.0), &ui.fmt.body_semi, ui.theme.text);
    }
    y += ov_h + 14.0;

    // 2. Charging & USB / Boot Settings Card
    let set_h = 214.0;
    let set_r = Rect::new(x, y, w, set_h);
    ui.draw_card(set_r);
    let mut sy = set_r.y + 14.0;

    ui.draw_text("充电模式", Rect::new(set_r.x + 16.0, sy, 140.0, 18.0), &ui.fmt.small, ui.theme.text_sub);
    sy += 20.0;
    let bat_modes = [
        ("养护模式 (推荐长期插电)", snap.battery_mode == BatteryMode::Conservation, Some(ui.theme.success), UiAction::SetBatteryMode(BatteryMode::Conservation)),
        ("常规充电", snap.battery_mode == BatteryMode::Normal, None, UiAction::SetBatteryMode(BatteryMode::Normal)),
        ("快速充电", snap.battery_mode == BatteryMode::RapidCharge, Some(ui.theme.warning), UiAction::SetBatteryMode(BatteryMode::RapidCharge)),
    ];
    ui.draw_pill_group(Rect::new(set_r.x + 16.0, sy, set_r.w - 32.0, 36.0), &bat_modes);
    sy += 46.0;

    ui.draw_text("关机 USB 供电 (Always-On USB)", Rect::new(set_r.x + 16.0, sy, 260.0, 18.0), &ui.fmt.small, ui.theme.text_sub);
    sy += 20.0;
    let usb_modes = [
        ("关闭", snap.always_on_usb == AlwaysOnUsbMode::Off, None, UiAction::SetAlwaysOnUsb(AlwaysOnUsbMode::Off)),
        ("仅插电休眠供电", snap.always_on_usb == AlwaysOnUsbMode::OnWhenSleeping, None, UiAction::SetAlwaysOnUsb(AlwaysOnUsbMode::OnWhenSleeping)),
        ("始终供电 (含电池)", snap.always_on_usb == AlwaysOnUsbMode::OnAlways, Some(ui.theme.warning), UiAction::SetAlwaysOnUsb(AlwaysOnUsbMode::OnAlways)),
    ];
    ui.draw_pill_group(Rect::new(set_r.x + 16.0, sy, set_r.w - 32.0, 36.0), &usb_modes);
    sy += 46.0;

    if snap.supports_instant_boot {
        let half = (set_r.w - 24.0) * 0.5;
        ui.draw_toggle_row(
            Rect::new(set_r.x + 8.0, sy, half, 38.0),
            "插入原装电源自动开机",
            "",
            snap.instant_boot_ac,
            UiAction::ToggleInstantBootAc,
        );
        ui.draw_toggle_row(
            Rect::new(set_r.x + 16.0 + half, sy, half, 38.0),
            "插入 USB-PD 自动开机",
            "",
            snap.instant_boot_usb_pd,
            UiAction::ToggleInstantBootUsbPd,
        );
    }
    y += set_h + 14.0;

    // 3. Windows Power Plans Card
    let plan_rows = snap.power_plans.len().max(1);
    let pp_h = 84.0 + (plan_rows as f32) * 38.0;
    let pp_r = Rect::new(x, y, w, pp_h);
    ui.draw_card(pp_r);
    ui.draw_text("Windows 电源计划", Rect::new(pp_r.x + 16.0, pp_r.y + 12.0, 200.0, 22.0), &ui.fmt.h2, ui.theme.text);

    ui.draw_toggle_row(
        Rect::new(pp_r.x + 8.0, pp_r.y + 38.0, pp_r.w - 16.0, 36.0),
        "切换性能模式时自动同步电源计划",
        "",
        cfg.power_plan_mapping_enabled,
        UiAction::TogglePowerPlanMapping,
    );

    let mut py = pp_r.y + 78.0;
    for plan in &snap.power_plans {
        let row = Rect::new(pp_r.x + 16.0, py, pp_r.w - 32.0, 32.0);
        let hovered = ui.register_click(row, UiAction::SetPowerPlan(plan.guid.clone()));
        if plan.is_active {
            ui.fill_rrect(row, 6.0, ui.theme.accent_soft);
            ui.stroke_rrect(row, 6.0, 1.0, ui.theme.accent);
        } else if hovered {
            ui.fill_rrect(row, 6.0, ui.theme.hover);
        }
        ui.draw_text(
            &plan.name,
            Rect::new(row.x + 12.0, row.y, 260.0, row.h),
            if plan.is_active { &ui.fmt.body_semi } else { &ui.fmt.body },
            if plan.is_active { ui.theme.accent } else { ui.theme.text },
        );
        ui.draw_text(
            if plan.is_active { "当前激活" } else { &plan.guid },
            Rect::new(row.x + 260.0, row.y, row.w - 272.0, row.h),
            &ui.fmt.small_right,
            if plan.is_active { ui.theme.accent } else { ui.theme.text_muted },
        );
        py += 38.0;
    }

    y + pp_h
}

fn render_automation(
    ui: &mut UiCtx<'_>,
    x: f32,
    mut y: f32,
    w: f32,
    snap: &HardwareSnapshot,
    cfg: &AppConfig,
) -> f32 {
    ui.draw_text("自动化与偏好设置", Rect::new(x, y, 260.0, 28.0), &ui.fmt.h1, ui.theme.text);
    ui.draw_text(
        "基于 Win32 原生电源广播事件驱动（零轮询、零后台 CPU 占用）",
        Rect::new(x, y + 28.0, w, 18.0),
        &ui.fmt.small,
        ui.theme.text_sub,
    );
    y += 58.0;

    // 1. Quick Actions (强制休眠独显 + Active dGPU apps list)
    let procs = &snap.sensors.gpu.active_processes;
    let qa_h = 112.0;
    let qa_r = Rect::new(x, y, w, qa_h);
    ui.draw_card(qa_r);
    ui.draw_text("独显快捷控制", Rect::new(qa_r.x + 16.0, qa_r.y + 12.0, 160.0, 22.0), &ui.fmt.h2, ui.theme.text);

    let proc_summary = if snap.sensors.gpu.state == GpuPowerState::PoweredOff {
        "独立显卡当前已休眠（0 W）".into()
    } else if procs.is_empty() {
        "当前无用户进程占用独立显卡".into()
    } else {
        let names: Vec<_> = procs.iter().take(6).map(|p| p.name.as_str()).collect();
        format!("占用进程 ({}): {}", procs.len(), names.join(", "))
    };
    ui.draw_text(
        &proc_summary,
        Rect::new(qa_r.x + 16.0, qa_r.y + 38.0, qa_r.w - 32.0, 20.0),
        &ui.fmt.small,
        ui.theme.text_sub,
    );

    ui.draw_button(
        Rect::new(qa_r.x + 16.0, qa_r.y + 66.0, 152.0, 32.0),
        "强制休眠独显 (结束进程)",
        ButtonStyle::Danger,
        UiAction::KillGpuProcesses,
    );
    ui.draw_button(
        Rect::new(qa_r.x + 178.0, qa_r.y + 66.0, 128.0, 32.0),
        "重启独显设备",
        ButtonStyle::Secondary,
        UiAction::RestartGpu,
    );
    ui.draw_button(
        Rect::new(qa_r.x + qa_r.w - 178.0, qa_r.y + 66.0, 162.0, 32.0),
        "从旧版 LLT 重新导入",
        ButtonStyle::Secondary,
        UiAction::ImportFromLlt,
    );
    y += qa_h + 14.0;

    // 2. AC Plug / Unplug Automation Rules
    let auto_h = 198.0;
    let auto_r = Rect::new(x, y, w, auto_h);
    ui.draw_card(auto_r);
    ui.draw_toggle_row(
        Rect::new(auto_r.x + 8.0, auto_r.y + 8.0, auto_r.w - 16.0, 42.0),
        "启用电源插拔自动化",
        "插入或拔出电源适配器时自动切换性能模式与刷新率",
        cfg.automation.enabled,
        UiAction::ToggleAutomationMaster,
    );

    let rule_y1 = auto_r.y + 58.0;
    render_rule_row(
        ui,
        Rect::new(auto_r.x + 16.0, rule_y1, auto_r.w - 32.0, 58.0),
        "接通电源适配器时",
        &cfg.automation.on_ac_connected,
        UiAction::ToggleAcConnectRule,
        UiAction::CycleAcConnectPowerMode,
        UiAction::CycleAcConnectRefreshRate,
    );

    let rule_y2 = auto_r.y + 126.0;
    render_rule_row(
        ui,
        Rect::new(auto_r.x + 16.0, rule_y2, auto_r.w - 32.0, 58.0),
        "断开电源（电池供电）时",
        &cfg.automation.on_ac_disconnected,
        UiAction::ToggleAcDisconnectRule,
        UiAction::CycleAcDisconnectPowerMode,
        UiAction::CycleAcDisconnectRefreshRate,
    );
    y += auto_h + 14.0;

    // 3. App Preferences
    let pref_h = 330.0;
    let pref_r = Rect::new(x, y, w, pref_h);
    ui.draw_card(pref_r);
    let mut py = pref_r.y + 12.0;
    ui.draw_text("轻量化与系统设置", Rect::new(pref_r.x + 16.0, py, 200.0, 22.0), &ui.fmt.h2, ui.theme.text);
    py += 28.0;

    ui.draw_toggle_row(
        Rect::new(pref_r.x + 8.0, py, pref_r.w - 16.0, 42.0),
        "开机自动启动（后台静默最小化到托盘）",
        "通过系统计划任务以管理员权限免 UAC 弹窗启动",
        snap.autorun_enabled,
        UiAction::ToggleAutorun,
    );
    py += 44.0;

    ui.draw_toggle_row(
        Rect::new(pref_r.x + 8.0, py, pref_r.w - 16.0, 42.0),
        "关闭窗口时隐藏到系统托盘",
        "隐藏后自动暂停所有传感器轮询，后台 CPU 占用 0%",
        cfg.minimize_on_close,
        UiAction::ToggleMinimizeOnClose,
    );
    py += 44.0;

    ui.draw_toggle_row(
        Rect::new(pref_r.x + 8.0, py, pref_r.w - 16.0, 42.0),
        "显示屏幕底部 OSD 状态提示",
        "切换性能模式、刷新率、背光或触发自动化时浮窗提示",
        cfg.show_osd,
        UiAction::ToggleShowOsd,
    );
    py += 48.0;

    // Theme + Poll interval side by side
    let half = (pref_r.w - 44.0) * 0.5;
    ui.draw_text("外观主题", Rect::new(pref_r.x + 16.0, py, 100.0, 18.0), &ui.fmt.small, ui.theme.text_sub);
    ui.draw_text("窗口打开时传感器刷新间隔", Rect::new(pref_r.x + 28.0 + half, py, 200.0, 18.0), &ui.fmt.small, ui.theme.text_sub);
    py += 20.0;

    let themes = [
        ("跟随系统", cfg.theme == ThemePreference::System, None, UiAction::SetTheme(ThemePreference::System)),
        ("深色", cfg.theme == ThemePreference::Dark, None, UiAction::SetTheme(ThemePreference::Dark)),
        ("浅色", cfg.theme == ThemePreference::Light, None, UiAction::SetTheme(ThemePreference::Light)),
    ];
    ui.draw_pill_group(Rect::new(pref_r.x + 16.0, py, half, 32.0), &themes);

    let polls = [
        ("1.0s", cfg.sensor_poll_ms == 1000, None, UiAction::SetPollInterval(1000)),
        ("1.5s", cfg.sensor_poll_ms == 1500, None, UiAction::SetPollInterval(1500)),
        ("2.0s", cfg.sensor_poll_ms == 2000, None, UiAction::SetPollInterval(2000)),
        ("3.0s", cfg.sensor_poll_ms == 3000, None, UiAction::SetPollInterval(3000)),
    ];
    ui.draw_pill_group(Rect::new(pref_r.x + 28.0 + half, py, half, 32.0), &polls);
    py += 44.0;

    // Text rendering mode + UI font family side by side
    ui.draw_text("字体渲染模式 (DirectWrite)", Rect::new(pref_r.x + 16.0, py, 200.0, 18.0), &ui.fmt.small, ui.theme.text_sub);
    if ui.has_noto_sans {
        ui.draw_text("界面字体", Rect::new(pref_r.x + 28.0 + half, py, 160.0, 18.0), &ui.fmt.small, ui.theme.text_sub);
    }
    py += 20.0;

    let render_modes = [
        ("ClearType 子像素", cfg.text_render_mode == TextRenderMode::ClearType, None, UiAction::SetTextRenderMode(TextRenderMode::ClearType)),
        ("灰度平滑 (无彩边)", cfg.text_render_mode == TextRenderMode::Grayscale, None, UiAction::SetTextRenderMode(TextRenderMode::Grayscale)),
    ];
    ui.draw_pill_group(
        Rect::new(pref_r.x + 16.0, py, if ui.has_noto_sans { half } else { pref_r.w - 32.0 }, 32.0),
        &render_modes,
    );

    if ui.has_noto_sans {
        let fonts = [
            ("Win11 默认", cfg.font_preference == FontPreference::SystemDefault, None, UiAction::SetFontPreference(FontPreference::SystemDefault)),
            ("思源黑体 (Noto)", cfg.font_preference == FontPreference::NotoSans, None, UiAction::SetFontPreference(FontPreference::NotoSans)),
        ];
        ui.draw_pill_group(Rect::new(pref_r.x + 28.0 + half, py, half, 32.0), &fonts);
    }

    y + pref_h
}

fn render_rule_row(
    ui: &mut UiCtx<'_>,
    rect: Rect,
    title: &str,
    rule: &crate::config::PowerRule,
    toggle_act: UiAction,
    cycle_pm: UiAction,
    cycle_rr: UiAction,
) {
    ui.fill_rrect(rect, 8.0, ui.theme.card_alt);
    ui.stroke_rrect(rect, 8.0, 1.0, ui.theme.border);

    ui.draw_text(
        title,
        Rect::new(rect.x + 14.0, rect.y + 8.0, 220.0, 20.0),
        &ui.fmt.body_semi,
        ui.theme.text,
    );
    ui.draw_text(
        if rule.enabled { "已启用 · 点击右侧按钮循环切换动作" } else { "已停用" },
        Rect::new(rect.x + 14.0, rect.y + 30.0, 240.0, 18.0),
        &ui.fmt.small,
        ui.theme.text_muted,
    );

    let pm_label = match rule.power_mode {
        Some(m) => format!("性能：{}", m.label()),
        None => "性能：不改变".into(),
    };
    let rr_label = match rule.refresh_rate_hz {
        Some(hz) => format!("刷新率：{hz}Hz"),
        None => "刷新率：不改变".into(),
    };

    ui.draw_button(
        Rect::new(rect.x + rect.w - 318.0, rect.y + 13.0, 118.0, 32.0),
        &pm_label,
        ButtonStyle::Secondary,
        cycle_pm,
    );
    ui.draw_button(
        Rect::new(rect.x + rect.w - 192.0, rect.y + 13.0, 118.0, 32.0),
        &rr_label,
        ButtonStyle::Secondary,
        cycle_rr,
    );
    ui.draw_button(
        Rect::new(rect.x + rect.w - 66.0, rect.y + 13.0, 54.0, 32.0),
        if rule.enabled { "开" } else { "关" },
        if rule.enabled { ButtonStyle::Primary } else { ButtonStyle::Secondary },
        toggle_act,
    );
}

fn render_about(
    ui: &mut UiCtx<'_>,
    x: f32,
    mut y: f32,
    w: f32,
    snap: &HardwareSnapshot,
    mem_mb: f32,
) -> f32 {
    ui.draw_text("设备与关于", Rect::new(x, y, 220.0, 28.0), &ui.fmt.h1, ui.theme.text);
    ui.draw_text(
        "LegionKit v1.0.0 — 纯 Rust 原生重写的联想拯救者超轻量化控制工具",
        Rect::new(x, y + 28.0, w, 18.0),
        &ui.fmt.small,
        ui.theme.text_sub,
    );
    y += 58.0;

    // Hardware Spec Card
    let m = &snap.machine;
    let hw_h = 240.0;
    let hw_r = Rect::new(x, y, w, hw_h);
    ui.draw_card(hw_r);
    ui.draw_text("当前设备硬件档案", Rect::new(hw_r.x + 16.0, hw_r.y + 12.0, 200.0, 22.0), &ui.fmt.h2, ui.theme.text);

    let rows = [
        ("机型系列", format!("{} ({})", m.system_family, m.model)),
        ("BIOS 版本", format!("{} · SmartFan Gen {}", m.bios_version, m.smart_fan_version)),
        ("处理器", m.cpu_name.clone()),
        ("独立显卡", if !snap.sensors.gpu.name.is_empty() { snap.sensors.gpu.name.clone() } else { m.gpu_name.clone() }),
        ("系统内存", format!("{} GB", m.ram_gb)),
        (
            "底层驱动状态",
            format!(
                "WMI: {}  ·  EnergyDrv: {}  ·  自定义能力: {} 项",
                if snap.initialized { "已连接 (持久缓存)" } else { "初始化中" },
                if snap.supports_energy_drv { "正常" } else { "未检测到" },
                snap.godmode_caps.params.len()
            ),
        ),
        ("LegionKit 实时内存", format!("{:.1} MB (纯原生 Win32 + Direct2D，无 .NET / WebView2)", mem_mb)),
    ];

    let mut ry = hw_r.y + 44.0;
    for (k, v) in rows {
        ui.draw_text(k, Rect::new(hw_r.x + 16.0, ry, 130.0, 22.0), &ui.fmt.small, ui.theme.text_muted);
        ui.draw_text(&v, Rect::new(hw_r.x + 150.0, ry, hw_r.w - 166.0, 22.0), &ui.fmt.body, ui.theme.text);
        ry += 26.0;
    }
    y += hw_h + 14.0;

    // Minimal Open Source Repository Card
    let info_h = 64.0;
    let info_r = Rect::new(x, y, w, info_h);
    ui.draw_card(info_r);
    ui.draw_text(
        "GitHub 开源仓库",
        Rect::new(info_r.x + 16.0, info_r.y + 12.0, 200.0, 20.0),
        &ui.fmt.body_semi,
        ui.theme.text,
    );
    ui.draw_text(
        "https://github.com/HanKuCha/LegionKit",
        Rect::new(info_r.x + 16.0, info_r.y + 34.0, info_r.w - 200.0, 18.0),
        &ui.fmt.small,
        ui.theme.text_sub,
    );
    ui.draw_button(
        Rect::new(info_r.x + info_r.w - 176.0, info_r.y + 16.0, 160.0, 32.0),
        "打开 GitHub 开源仓库",
        ButtonStyle::Primary,
        UiAction::OpenGithub,
    );

    y + info_h
}

pub fn render_toast_bar(ui: &mut UiCtx<'_>, win_w: f32, win_h: f32, snap: &HardwareSnapshot) {
    let Some((raw_msg, when)) = &snap.last_toast else {
        return;
    };
    if when.elapsed().as_secs_f32() > 4.2 {
        return;
    }
    // Flatten any line breaks so text never overflows vertically out of the toast box!
    let clean: String = raw_msg
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let display_msg = if clean.trim().is_empty() {
        "操作失败：未知错误".to_string()
    } else {
        clean
    };

    let char_count = display_msg.chars().count();
    let max_w = (win_w - SIDEBAR_W - 48.0).clamp(320.0, 620.0);
    let ideal_w = (char_count as f32 * 13.5 + 48.0).clamp(260.0, max_w);
    let bar_h = if (char_count as f32 * 13.5 + 48.0) > max_w {
        48.0
    } else {
        36.0
    };
    let bx = SIDEBAR_W + (win_w - SIDEBAR_W - ideal_w) * 0.5;
    let by = win_h - bar_h - 16.0;
    let r = Rect::new(bx, by, ideal_w, bar_h);
    let is_err = display_msg.starts_with('⚠');
    let accent = if is_err { ui.theme.danger } else { ui.theme.accent };
    ui.fill_rrect(r, 8.0, ui.theme.card);
    ui.stroke_rrect(
        r,
        8.0,
        1.2,
        rgba(
            (accent.r * 255.0) as u8,
            (accent.g * 255.0) as u8,
            (accent.b * 255.0) as u8,
            0.75,
        ),
    );
    ui.draw_text(
        &display_msg,
        Rect::new(r.x + 14.0, r.y + 2.0, r.w - 28.0, r.h - 4.0),
        if bar_h > 40.0 { &ui.fmt.wrap_body } else { &ui.fmt.body_center },
        if is_err { ui.theme.danger } else { ui.theme.text },
    );
}
