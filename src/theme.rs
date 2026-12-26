//! 主题：所有颜色只从这里取，界面代码不允许出现裸色值。
//! 强调色在两套主题里都保持青蓝 #4C9EFF。

use eframe::egui::{self, Color32, Rounding, Stroke, Visuals};

pub const ACCENT: Color32 = Color32::from_rgb(0x4C, 0x9E, 0xFF);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

impl ThemeMode {
    pub fn parse(s: &str) -> Self {
        match s {
            "light" => Self::Light,
            _ => Self::Dark,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub mode: ThemeMode,
    /// 窗口背景
    pub bg: Color32,
    /// 画布底色（图像之外的区域）
    pub canvas: Color32,
    /// 浮动工具条 / 面板底色
    pub bar: Color32,
    /// 1px 分割线 / 边框
    pub border: Color32,
    /// 主文字
    pub text: Color32,
    /// 次要文字（状态行、小标签）
    pub text_dim: Color32,
    /// 强调色
    pub accent: Color32,
    /// 悬停底色
    pub hover: Color32,
    /// 关闭按钮悬停
    pub danger: Color32,
    /// 阴影
    pub shadow: Color32,
}

impl Theme {
    pub fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            bg: Color32::from_rgb(0x1B, 0x1D, 0x21),
            canvas: Color32::from_rgb(0x14, 0x16, 0x19),
            bar: Color32::from_rgb(0x25, 0x28, 0x2D),
            border: Color32::from_rgb(0x3A, 0x3E, 0x45),
            text: Color32::from_rgb(0xE6, 0xE8, 0xEB),
            text_dim: Color32::from_rgb(0x9A, 0xA0, 0xA8),
            accent: ACCENT,
            hover: Color32::from_rgb(0x32, 0x36, 0x3C),
            danger: Color32::from_rgb(0xC4, 0x2B, 0x1C),
            shadow: Color32::from_black_alpha(90),
        }
    }

    pub fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            bg: Color32::from_rgb(0xF6, 0xF7, 0xF9),
            canvas: Color32::from_rgb(0xE9, 0xEB, 0xEE),
            bar: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            border: Color32::from_rgb(0xD8, 0xDC, 0xE1),
            text: Color32::from_rgb(0x1F, 0x23, 0x28),
            text_dim: Color32::from_rgb(0x6B, 0x72, 0x7B),
            accent: ACCENT,
            hover: Color32::from_rgb(0xEC, 0xEF, 0xF3),
            danger: Color32::from_rgb(0xC4, 0x2B, 0x1C),
            shadow: Color32::from_black_alpha(40),
        }
    }

    pub fn of(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::dark(),
            ThemeMode::Light => Self::light(),
        }
    }

    /// 应用到 egui 全局样式。
    pub fn apply(&self, ctx: &eframe::egui::Context) {
        let mut v = match self.mode {
            ThemeMode::Dark => Visuals::dark(),
            ThemeMode::Light => Visuals::light(),
        };
        v.panel_fill = self.bg;
        v.window_fill = self.bg;
        v.extreme_bg_color = self.canvas;
        v.faint_bg_color = self.hover;
        v.override_text_color = Some(self.text);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.border);
        v.widgets.inactive.bg_fill = self.bar;
        v.widgets.inactive.weak_bg_fill = self.bar;
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, self.text);
        v.widgets.hovered.bg_fill = self.hover;
        v.widgets.hovered.weak_bg_fill = self.hover;
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, self.text);
        v.widgets.active.bg_fill = self.accent;
        v.widgets.active.weak_bg_fill = self.accent;
        v.selection.bg_fill = self.accent.gamma_multiply(0.45);
        v.selection.stroke = Stroke::new(1.0, self.accent);
        v.window_stroke = Stroke::new(1.0, self.border);
        v.window_rounding = Rounding::same(10.0);
        v.menu_rounding = Rounding::same(8.0);
        ctx.set_visuals(v);

        let mut style = (*ctx.style()).clone();
        style.spacing.item_spacing = egui::vec2(6.0, 4.0);
        style.spacing.button_padding = egui::vec2(8.0, 4.0);
        ctx.set_style(style);
    }
}

