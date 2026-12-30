//! 主题：所有颜色只从这里取，界面代码不允许出现裸色值。
//! 强调色在两套主题里都保持青蓝 #4C9EFF；用作「主按钮底色 / 文字」时分别用
//! `accent_fill`、`accent_text`，保证其上的文字或它自身的文字对比度 ≥ 4.5:1。

use eframe::egui::{self, Color32, Rounding, Stroke, Visuals};

pub const ACCENT: Color32 = Color32::from_rgb(0x4C, 0x9E, 0xFF);

/// 设置里保存的主题选项："system" 跟随 Windows 应用主题 / "dark" / "light"。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Dark,
    Light,
}

impl ThemeMode {
    pub fn parse(s: &str) -> Self {
        match s {
            "system" => Self::System,
            "light" => Self::Light,
            _ => Self::Dark,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::System => "跟随系统",
            Self::Dark => "深色",
            Self::Light => "浅色",
        }
    }
    /// 解析成实际生效的明暗：跟随系统读 Windows 应用主题，读不到按深色。
    pub fn resolve(&self) -> ThemeMode {
        match self {
            Self::Light => Self::Light,
            Self::Dark => Self::Dark,
            Self::System => match crate::system::apps_use_light_theme() {
                Some(true) => Self::Light,
                _ => Self::Dark,
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    /// 实际生效的明暗（永远是 Dark 或 Light）。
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
    /// 强调色（装饰：选框、进度、焦点描边）
    pub accent: Color32,
    /// 主按钮底色（其上的文字用 `on_accent`）
    pub accent_fill: Color32,
    /// 主按钮上的文字
    pub on_accent: Color32,
    /// 当文字 / 图标用的强调色
    pub accent_text: Color32,
    /// 悬停底色
    pub hover: Color32,
    /// 控件轨道 / 未选中方框底色（滑块轨道、复选框底）
    pub control: Color32,
    /// 关闭按钮悬停底色
    pub danger: Color32,
    /// 危险文字（浅色 / 深色各取与底色对比 ≥ 4.5:1 的一档）
    pub danger_text: Color32,
    /// 阴影
    pub shadow: Color32,
    /// 弹窗 / 引导页的遮罩
    pub scrim: Color32,
    /// 缩略图浮层遮罩（更重）
    pub scrim_strong: Color32,
    /// 裁切模式的遮罩（比弹窗遮罩重：浮在遮罩上的状态行要看得清）
    pub crop_scrim: Color32,
    /// 浮在遮罩上的文字（裁切状态行）
    pub scrim_text: Color32,
    /// 图片四周 1px 边界线（深色比画布亮一档，浅色比画布深一档）
    pub img_line: Color32,
    /// 图片外沿柔和投影基色（多层叠加用；alpha 即最内层浓度）
    pub img_shadow: Color32,
    /// 透明棋盘格两档颜色（a 为左上角格）
    pub checker_a: Color32,
    pub checker_b: Color32,
    /// 裁切三分参考线
    pub crop_guide: Color32,
    /// 裁切手柄填充 / 描边
    pub handle_fill: Color32,
    pub handle_stroke: Color32,
    /// 分组卡片底（设置页、信息卡：在 `bg` 表面上抬一档）
    pub card: Color32,
    /// 分组卡片边框（比 `border` 淡一档）
    pub card_border: Color32,
    /// 滑块 / 开关旋钮填充
    pub knob: Color32,
    /// 弱强调底（导航选中项、开关关闭态的高亮）
    pub accent_soft: Color32,
    /// 是否处于玻璃（系统亚克力 / 模糊）模式：面板与画布使用半透明底色
    pub glass: bool,
    /// 玻璃模式下窗口最底层的半透明基调色（`clear_color` 用；非玻璃模式不使用）
    pub glass_base: Color32,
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
            accent_fill: Color32::from_rgb(0x2A, 0x6B, 0xD1),
            on_accent: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            // 比装饰色 #4C9EFF 提亮一档：在 hover 底（深色里最亮的底）上也 >= 4.5:1
            accent_text: Color32::from_rgb(0x66, 0xAD, 0xFF),
            hover: Color32::from_rgb(0x32, 0x36, 0x3C),
            control: Color32::from_rgb(0x30, 0x34, 0x3A),
            danger: Color32::from_rgb(0xC4, 0x2B, 0x1C),
            danger_text: Color32::from_rgb(0xFF, 0xA8, 0xA0),
            shadow: Color32::from_black_alpha(90),
            scrim: Color32::from_black_alpha(150),
            scrim_strong: Color32::from_black_alpha(178),
            crop_scrim: Color32::from_black_alpha(150),
            scrim_text: Color32::from_rgb(0x9A, 0xA0, 0xA8),
            img_line: Color32::from_rgb(0x4A, 0x4F, 0x58),
            img_shadow: Color32::from_black_alpha(220),
            checker_a: Color32::from_rgb(0x2A, 0x2C, 0x31),
            checker_b: Color32::from_rgb(0x33, 0x36, 0x3C),
            crop_guide: Color32::from_white_alpha(70),
            handle_fill: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            handle_stroke: ACCENT,
            card: Color32::from_rgb(0x25, 0x28, 0x2D),
            card_border: Color32::from_rgb(0x34, 0x38, 0x40),
            knob: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            accent_soft: Color32::from_rgb(0x27, 0x38, 0x52),
            glass: false,
            glass_base: Color32::from_rgb(0x1B, 0x1D, 0x21),
        }
    }

    pub fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            bg: Color32::from_rgb(0xF6, 0xF7, 0xF9),
            canvas: Color32::from_rgb(0xE9, 0xEB, 0xEE),
            bar: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            border: Color32::from_rgb(0xD0, 0xD5, 0xDB),
            text: Color32::from_rgb(0x1F, 0x23, 0x28),
            text_dim: Color32::from_rgb(0x5E, 0x65, 0x6E),
            accent: ACCENT,
            accent_fill: Color32::from_rgb(0x2A, 0x6B, 0xD1),
            on_accent: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            accent_text: Color32::from_rgb(0x17, 0x5C, 0xB8),
            hover: Color32::from_rgb(0xEC, 0xEF, 0xF3),
            control: Color32::from_rgb(0xC4, 0xC9, 0xD1),
            danger: Color32::from_rgb(0xC4, 0x2B, 0x1C),
            danger_text: Color32::from_rgb(0xC4, 0x2B, 0x1C),
            shadow: Color32::from_black_alpha(40),
            scrim: Color32::from_black_alpha(96),
            scrim_strong: Color32::from_black_alpha(110),
            crop_scrim: Color32::from_black_alpha(150),
            scrim_text: Color32::from_rgb(0xF0, 0xF1, 0xF3),
            img_line: Color32::from_rgb(0xA4, 0xAC, 0xB7),
            img_shadow: Color32::from_black_alpha(96),
            checker_a: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            checker_b: Color32::from_rgb(0xE9, 0xEB, 0xEE),
            crop_guide: Color32::from_black_alpha(80),
            handle_fill: Color32::from_rgb(0x2A, 0x6B, 0xD1),
            handle_stroke: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            card: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            card_border: Color32::from_rgb(0xE1, 0xE5, 0xEA),
            knob: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            accent_soft: Color32::from_rgb(0xE3, 0xEF, 0xFF),
            glass: false,
            glass_base: Color32::from_rgb(0xF6, 0xF7, 0xF9),
        }
    }

    pub fn of(mode: ThemeMode) -> Self {
        Self::of_glass(mode, false)
    }

    /// 按主题与玻璃开关生成主题。玻璃模式下底色 / 画布 / 面板 / 卡片改为半透明，
    /// 让 DWM 模糊背景透出来，同时保持文字与控件对比度（最坏情况：背后是纯白 / 纯黑）。
    pub fn of_glass(mode: ThemeMode, glass: bool) -> Self {
        let mut t = match mode.resolve() {
            ThemeMode::Light => Self::light(),
            _ => Self::dark(),
        };
        if glass {
            t.enable_glass();
        }
        t
    }

    fn enable_glass(&mut self) {
        self.glass = true;
        if self.is_light() {
            // 浅色玻璃：窗口基底用半透明浅灰白（主画布不再叠 canvas 底色，避免叠加后把
            // 系统模糊盖住）；基底在 clear 阶段按 sRGB 码值预乘，alpha 190 时背景透出约 1/4，
            // 既保留轻度磨砂玻璃感，又不会过曝发白；背景可能很暗，次要文字加深以保持对比度。
            self.glass_base = Color32::from_rgba_unmultiplied(0xF4, 0xF6, 0xF9, 190);
            self.bg = Color32::from_rgba_unmultiplied(0xF8, 0xF9, 0xFB, 80);
            self.bar = Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 92);
            self.canvas = Color32::from_rgba_unmultiplied(0xE9, 0xEB, 0xEE, 50);
            self.card = Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 150);
            self.card_border = Color32::from_rgba_unmultiplied(0xC8, 0xCE, 0xD6, 170);
            self.border = Color32::from_rgba_unmultiplied(0xC4, 0xCA, 0xD2, 150);
            self.hover = Color32::from_rgba_unmultiplied(0xE6, 0xEA, 0xEF, 170);
            self.control = Color32::from_rgba_unmultiplied(0xC4, 0xC9, 0xD1, 210);
            self.text_dim = Color32::from_rgb(0x25, 0x2B, 0x32);
            self.accent_soft = Color32::from_rgba_unmultiplied(0xD5, 0xE6, 0xFC, 190);
        } else {
            // 深色玻璃：深色半透明基底 + 单层画布叠色（总不透明度约 0.79），背后纯白时
            // 仍为深灰底浅字，同时保留约 1/5 以上的背景模糊透出。
            self.glass_base = Color32::from_rgba_unmultiplied(0x15, 0x17, 0x1B, 170);
            self.bg = Color32::from_rgba_unmultiplied(0x1E, 0x21, 0x26, 86);
            self.bar = Color32::from_rgba_unmultiplied(0x25, 0x28, 0x2D, 92);
            self.canvas = Color32::from_rgba_unmultiplied(0x14, 0x16, 0x19, 92);
            self.card = Color32::from_rgba_unmultiplied(0x25, 0x28, 0x2D, 120);
            self.card_border = Color32::from_rgba_unmultiplied(0x4A, 0x4E, 0x56, 150);
            self.border = Color32::from_rgba_unmultiplied(0x4A, 0x4E, 0x56, 150);
            self.hover = Color32::from_rgba_unmultiplied(0x38, 0x3C, 0x43, 150);
            self.control = Color32::from_rgba_unmultiplied(0x38, 0x3C, 0x43, 205);
            self.text_dim = Color32::from_rgb(0xD0, 0xD5, 0xDC);
            self.accent_soft = Color32::from_rgba_unmultiplied(0x2B, 0x44, 0x66, 180);
        }
    }

    pub fn is_light(&self) -> bool {
        self.mode == ThemeMode::Light
    }

    /// 主画布（图片区空白底）的填充色。浅色玻璃下不再叠画布底色：`glass_base` 单独
    /// 已经是浅灰白半透明，再叠浅色会把预乘 RGB 推到饱和白，完全遮住系统模糊。
    pub fn canvas_fill(&self) -> Color32 {
        if self.glass && self.is_light() {
            Color32::TRANSPARENT
        } else {
            self.canvas
        }
    }

    /// 标题栏底色。浅色玻璃下避免用浅色叠层（同样会饱和成白）；改用极淡黑色叠层，
    /// 既保留轻微层次又让背景模糊和文字对比度保持正常。
    pub fn titlebar_fill(&self) -> Color32 {
        if self.glass && self.is_light() {
            Color32::from_black_alpha(10)
        } else {
            self.bg
        }
    }

    /// 浮动表面（菜单 / 弹窗 / 工具条 / 画廊）底色：非玻璃用 `bar`；玻璃模式下用近乎不透明的
    /// 对应色，避免背后窗口内容透出干扰文字可读性。
    pub fn overlay(&self) -> Color32 {
        if self.glass {
            if self.is_light() {
                Color32::from_rgba_unmultiplied(0xFC, 0xFC, 0xFD, 238)
            } else {
                Color32::from_rgba_unmultiplied(0x25, 0x28, 0x2D, 240)
            }
        } else {
            self.bar
        }
    }

    /// 设置弹窗底色：非玻璃用 `bg`；玻璃模式下用近乎不透明的对应色。
    pub fn modal(&self) -> Color32 {
        if self.glass {
            if self.is_light() {
                Color32::from_rgba_unmultiplied(0xF7, 0xF8, 0xFA, 242)
            } else {
                Color32::from_rgba_unmultiplied(0x1B, 0x1D, 0x21, 242)
            }
        } else {
            self.bg
        }
    }

    /// 应用到 egui 全局样式。
    pub fn apply(&self, ctx: &eframe::egui::Context) {
        let mut v = if self.is_light() { Visuals::light() } else { Visuals::dark() };
        v.panel_fill = self.bg;
        v.window_fill = self.overlay();
        v.extreme_bg_color = self.canvas;
        v.faint_bg_color = self.hover;
        v.code_bg_color = self.hover;
        v.hyperlink_color = self.accent_text;
        v.override_text_color = Some(self.text);
        v.widgets.noninteractive.bg_fill = self.bg;
        v.widgets.noninteractive.weak_bg_fill = self.bg;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.border);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.text);
        v.widgets.inactive.bg_fill = self.control;
        v.widgets.inactive.weak_bg_fill = self.bar;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, self.border);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, self.text);
        v.widgets.hovered.bg_fill = self.hover;
        v.widgets.hovered.weak_bg_fill = self.hover;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, self.accent);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, self.text);
        v.widgets.active.bg_fill = self.accent_fill;
        v.widgets.active.weak_bg_fill = self.accent_fill;
        v.widgets.active.bg_stroke = Stroke::new(1.0, self.accent);
        // 注意：egui 的 RichText::strong() 取的就是 active.fg_stroke，这里不能换成 on_accent，
        // 否则浅色下标题文字会变成白字看不见。
        v.widgets.active.fg_stroke = Stroke::new(1.0, self.text);
        v.widgets.open.bg_fill = self.hover;
        v.widgets.open.weak_bg_fill = self.hover;
        v.widgets.open.bg_stroke = Stroke::new(1.0, self.border);
        v.widgets.open.fg_stroke = Stroke::new(1.0, self.text);
        v.selection.bg_fill = self.accent.gamma_multiply(if self.is_light() { 0.35 } else { 0.45 });
        v.selection.stroke = Stroke::new(1.0, self.accent_text);
        v.window_stroke = Stroke::new(1.0, self.border);
        v.window_rounding = Rounding::same(14.0);
        v.menu_rounding = Rounding::same(12.0);
        v.window_shadow = egui::epaint::Shadow {
            offset: egui::vec2(0.0, 8.0),
            blur: 24.0,
            spread: 0.0,
            color: self.shadow,
        };
        v.popup_shadow = egui::epaint::Shadow {
            offset: egui::vec2(0.0, 8.0),
            blur: 24.0,
            spread: 0.0,
            color: self.shadow,
        };
        // 固定 egui 内部的主题槽为 Dark，并把我们这一份 Visuals 写进 Dark 槽。
        // egui 自己的「跟随系统」会在 Windows 亮/暗切换时改用另一份默认 style 把配色盖掉；
        // 明暗完全由 Theme 自己管理，egui 只负责拿这份 style 画控件。
        ctx.set_theme(egui::ThemePreference::Dark);
        let mut style = (*ctx.style()).clone();
        style.visuals = v;
        style.spacing.item_spacing = egui::vec2(6.0, 4.0);
        style.spacing.button_padding = egui::vec2(8.0, 4.0);
        ctx.set_style_of(egui::Theme::Dark, style.clone());
        ctx.set_style(style);
    }
}