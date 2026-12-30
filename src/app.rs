//! 主界面（第一阶段）。
//!
//! 最终界面规范见 docs/UI_LAYOUT.md：
//! - 顶部 32px 自绘标题栏：图标 + 文件名（编辑时前面加模式名）+ 三个窗口按钮，不放功能；
//! - 功能全部在「窗口底部、水平居中、固定贴底」的浮动工具条里（圆角 12 / 柔和阴影）；
//! - 状态行固定在工具条正上方，一行居中，只读；
//! - 纯画布，无常驻缩略图；Tab 唤出模态缩略图浮层；
//! - 深/浅两套主题，颜色只从 `Theme` 取。
//!
//! 依赖版本固定在 eframe/egui 0.29 + wgpu 22（见 Cargo.toml），因此这里的 API 以该版本为准。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Rounding, Sense, Stroke, Vec2,
};
use eframe::egui_wgpu;

use crate::bench::{Bench, Stage};
use crate::bench2::{Bench2, Stage2};
use crate::decode::{self, DecodeOptions, Decoded};
use crate::mapped::PixelSource;
use crate::edit::{self, Filter, Op, Work};
use crate::encode::{self, SaveOpts};
use crate::plugins::PluginHost;
use crate::render::{self, Camera, RenderRes, TilePool, TilesCallback};
use crate::settings::Settings;
use crate::theme::{Theme, ThemeMode};
use crate::tiler::{Doc, TileKey, TileWorker};
use crate::update::{UpdateEvent, UpdateInfo};

const TITLE_H: f32 = 32.0;
const BAR_H: f32 = 52.0;
const STATUS_H: f32 = 18.0;
const BOTTOM_H: f32 = 52.0;

// ---- 统一视觉 token：右键菜单 / 设置弹窗 / 底部工具条 / 各类对话框共用同一套 ----
/// 浮动表面（工具条、画廊、设置弹窗、各对话框）圆角
const R_SURF: f32 = 14.0;
/// 菜单圆角
const R_MENU: f32 = 12.0;
/// 控件（按钮、输入框）圆角
const R_CTRL: f32 = 7.0;
/// 列表项 / 缩略图格悬停圆角
const R_ITEM: f32 = 8.0;
/// 控件标准高度
const CTRL_H: f32 = 30.0;
/// 浮动表面统一阴影
fn surface_shadow(theme: &Theme) -> egui::epaint::Shadow {
    egui::epaint::Shadow {
        offset: Vec2::new(0.0, 8.0),
        blur: 24.0,
        spread: 0.0,
        color: theme.shadow,
    }
}

/// 看图界面左右边缘的浮动切图按钮：直径 / 距窗口边缘 / 触发淡入的边缘热区宽度（逻辑像素）
const NAV_BTN_D: f32 = 44.0;
const NAV_BTN_MARGIN: f32 = 14.0;
const NAV_ZONE_W: f32 = 84.0;

/// 保持色相、只缩放 alpha（用于浮动按钮的淡入淡出）。
fn with_alpha(c: Color32, a: f32) -> Color32 {
    let a = a.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), ((c.a() as f32) * a).round() as u8)
}

/// 统一「浮动表面」：bar 底 + 1px border + 圆角 + 阴影。菜单 / 弹窗 / 工具条 / 画廊都用它。
fn surface_frame(theme: &Theme, radius: f32) -> egui::Frame {
    egui::Frame::none()
        .fill(theme.overlay())
        .stroke(Stroke::new(1.0, theme.border))
        .rounding(Rounding::same(radius))
        .shadow(surface_shadow(theme))
}

/// 颜色线性混合（t=0 取 a，t=1 取 b）。
fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()), m(a.a(), b.a()))
}

/// 主按钮（强调底 + 白字），统一高度 / 圆角 / 字号。
fn btn_primary(ui: &mut egui::Ui, label: &str, theme: &Theme) -> egui::Response {
    let galley = ui.fonts(|f| {
        f.layout_no_wrap(label.to_owned(), FontId::proportional(12.5), theme.on_accent)
    });
    let w = (galley.size().x + 32.0).max(76.0);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, CTRL_H), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let fill = if resp.is_pointer_button_down_on() {
        mix_color(theme.accent_fill, Color32::BLACK, 0.10)
    } else if resp.hovered() {
        mix_color(theme.accent_fill, Color32::WHITE, 0.12)
    } else {
        theme.accent_fill
    };
    ui.painter().rect_filled(r, Rounding::same(R_CTRL), fill);
    ui.painter().galley(
        Pos2::new(r.center().x - galley.size().x * 0.5, r.center().y - galley.size().y * 0.5),
        galley,
        theme.on_accent,
    );
    resp
}

/// 次按钮（透明底 + 1px 边框），与主按钮同高同圆角。
fn btn_secondary(ui: &mut egui::Ui, label: &str, theme: &Theme) -> egui::Response {
    let galley = ui.fonts(|f| {
        f.layout_no_wrap(label.to_owned(), FontId::proportional(12.5), theme.text)
    });
    let w = (galley.size().x + 32.0).max(76.0);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, CTRL_H), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.hovered() {
        ui.painter().rect_filled(r, Rounding::same(R_CTRL), theme.hover);
    }
    ui.painter().rect_stroke(r, Rounding::same(R_CTRL), Stroke::new(1.0, theme.border));
    ui.painter().galley(
        Pos2::new(r.center().x - galley.size().x * 0.5, r.center().y - galley.size().y * 0.5),
        galley,
        theme.text,
    );
    resp
}

/// 危险主按钮（关闭/删除确认用）。
fn btn_danger(ui: &mut egui::Ui, label: &str, theme: &Theme) -> egui::Response {
    let galley = ui.fonts(|f| {
        f.layout_no_wrap(label.to_owned(), FontId::proportional(12.5), theme.on_accent)
    });
    let w = (galley.size().x + 32.0).max(76.0);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, CTRL_H), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let fill = if resp.hovered() {
        mix_color(theme.danger, Color32::WHITE, 0.10)
    } else {
        theme.danger
    };
    ui.painter().rect_filled(r, Rounding::same(R_CTRL), fill);
    ui.painter().galley(
        Pos2::new(r.center().x - galley.size().x * 0.5, r.center().y - galley.size().y * 0.5),
        galley,
        theme.on_accent,
    );
    resp
}

/// 弹窗右上角关闭按钮（28×28 圆角悬停 + 手绘 ✕）。
fn dialog_close_btn(ui: &mut egui::Ui, theme: &Theme) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(28.0, 28.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().rect_filled(r, Rounding::same(R_CTRL), theme.hover);
    }
    let c = r.center();
    let h = 5.0;
    let st = Stroke::new(1.3, if resp.hovered() { theme.text } else { theme.text_dim });
    ui.painter().line_segment([Pos2::new(c.x - h, c.y - h), Pos2::new(c.x + h, c.y + h)], st);
    ui.painter().line_segment([Pos2::new(c.x + h, c.y - h), Pos2::new(c.x - h, c.y + h)], st);
    resp.clicked()
}

/// 全屏按钮图标（16px 栅格手绘，线宽与齿轮/最小化/最大化/关闭同一档 1.4–1.5）：
/// - 进入全屏：四支朝外的对角箭头（箭尖指向四角）
/// - 退出全屏：四支朝内的对角箭头（箭尖指向中心）
/// 相比「四个直角框」，箭头方向一眼可辨进入/退出，不会看成裁切角。
fn paint_fullscreen_icon(p: &egui::Painter, c: Pos2, color: Color32, exit: bool) {
    let s = Stroke::new(1.5, color);
    let r_tip = 5.6f32; // 箭尖离中心的距离
    let r_tail = 1.5f32; // 箭尾离中心的距离
    let head = 3.3f32; // 箭头两翼长度
    for (dx, dy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let (tip, tail) = if exit {
            (Pos2::new(c.x + dx * r_tail, c.y + dy * r_tail), Pos2::new(c.x + dx * r_tip, c.y + dy * r_tip))
        } else {
            (Pos2::new(c.x + dx * r_tip, c.y + dy * r_tip), Pos2::new(c.x + dx * r_tail, c.y + dy * r_tail))
        };
        p.line_segment([tail, tip], s);
        // 箭翼：从箭尖朝箭尾一侧沿水平 / 垂直各回一小段，形成 90° 箭头
        let ax = if tip.x >= tail.x { -head } else { head };
        let ay = if tip.y >= tail.y { -head } else { head };
        p.line_segment([tip, tip + Vec2::new(ax, 0.0)], s);
        p.line_segment([tip, tip + Vec2::new(0.0, ay)], s);
    }
}

/// 空态「打开图片」按钮里的相框图标。
fn paint_icon_open(p: &egui::Painter, c: Pos2, color: Color32) {
    let s = Stroke::new(1.4, color);
    let r = Rect::from_center_size(c, Vec2::new(15.0, 12.0));
    p.rect_stroke(r, Rounding::same(2.0), s);
    p.line_segment([Pos2::new(r.left() + 3.0, r.bottom() - 3.5), Pos2::new(r.center().x - 1.0, r.center().y - 0.5)], s);
    p.line_segment([Pos2::new(r.center().x - 1.0, r.center().y - 0.5), Pos2::new(r.right() - 3.0, r.bottom() - 3.5)], s);
    p.circle_filled(Pos2::new(r.right() - 4.0, r.top() + 3.5), 1.3, color);
}

/// 标题栏图标按钮（全屏 / 设置齿轮）：与窗口按钮同高，悬停给圆角底。
#[derive(Clone, Copy, PartialEq, Eq)]
enum TitleIcon {
    Fullscreen,
    Gear,
}

fn title_icon_btn(
    ui: &mut egui::Ui,
    kind: TitleIcon,
    theme: &Theme,
    active: bool,
    tip: &str,
) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(40.0, TITLE_H), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().rect_filled(
            Rect::from_min_size(r.min + Vec2::new(3.0, 4.0), Vec2::new(34.0, TITLE_H - 8.0)),
            Rounding::same(6.0),
            theme.hover,
        );
    }
    let color = if active {
        theme.accent_text
    } else if resp.hovered() {
        theme.text
    } else {
        theme.text_dim
    };
    match kind {
        TitleIcon::Fullscreen => paint_fullscreen_icon(ui.painter(), r.center(), color, active),
        TitleIcon::Gear => paint_icon(ui.painter(), r.center(), Icon::Gear, color),
    }
    resp.on_hover_text(tip)
}

/// 小地图布局：返回（外框矩形, 图像矩形）。固定右下角，宽 168、高不超过 132。
fn minimap_layout(canvas: Rect, img_w: u32, img_h: u32) -> (Rect, Rect) {
    let pad = 4.0;
    let max_w = 168.0f32;
    let max_h = 132.0f32;
    let aspect = img_w.max(1) as f32 / img_h.max(1) as f32;
    let mut iw = max_w;
    let mut ih = iw / aspect.max(1e-4);
    if ih > max_h {
        ih = max_h;
        iw = ih * aspect;
    }
    let iw = iw.max(20.0);
    let ih = ih.max(20.0);
    let box_rect = Rect::from_min_size(
        Pos2::new(
            canvas.right() - 18.0 - (iw + pad * 2.0),
            canvas.bottom() - 18.0 - (ih + pad * 2.0),
        ),
        Vec2::new(iw + pad * 2.0, ih + pad * 2.0),
    );
    let img_rect = box_rect.shrink(pad);
    (box_rect, img_rect)
}

/// 给小地图生成整图缩略贴图（显示方向，保持长宽比，最大边 220）。
fn make_minimap_texture(ctx: &egui::Context, doc: &Doc) -> egui::TextureHandle {
    let (dw, dh) = (doc.width.max(1), doc.height.max(1));
    let max_side = 220u32;
    let scale = (max_side as f32 / dw.max(dh) as f32).min(1.0);
    let tw = ((dw as f32 * scale).round() as u32).max(1);
    let th = ((dh as f32 * scale).round() as u32).max(1);
    let mut rgba = vec![0u8; (tw * th * 4) as usize];
    let pixels = doc.pixels.as_slice();
    for y in 0..th {
        let iy = (((y as f32 + 0.5) * dh as f32 / th as f32) as u32).min(dh - 1);
        for x in 0..tw {
            let ix = (((x as f32 + 0.5) * dw as f32 / tw as f32) as u32).min(dw - 1);
            let (sx, sy) = crate::tiler::orient_src(doc.orientation, ix, iy, doc.src_w, doc.src_h);
            let s = ((sy as usize) * doc.src_w as usize + sx as usize) * 4;
            let d = ((y as usize) * tw as usize + x as usize) * 4;
            if s + 4 <= pixels.len() {
                rgba[d] = pixels[s + 2];
                rgba[d + 1] = pixels[s + 1];
                rgba[d + 2] = pixels[s];
                rgba[d + 3] = pixels[s + 3];
            }
        }
    }
    let img = egui::ColorImage::from_rgba_unmultiplied([tw as usize, th as usize], &rgba);
    ctx.load_texture("minimap", img, egui::TextureOptions::LINEAR)
}

// 应用图标的原始 RGBA 位图（与 assets\icon.ico 各尺寸同源，由 assets\make_icon.py 生成）。
// 标题栏 / 设置页 / 引导卡片按显示尺寸取最接近的一档贴图，不把 1024 缩糊。
static ICON_RGBA: [(u32, &[u8]); 5] = [
    (16, include_bytes!("../assets/icon_16.rgba")),
    (20, include_bytes!("../assets/icon_20.rgba")),
    (24, include_bytes!("../assets/icon_24.rgba")),
    (32, include_bytes!("../assets/icon_32.rgba")),
    (48, include_bytes!("../assets/icon_48.rgba")),
];

/// 右键菜单里的动作。
#[derive(Clone, Copy, PartialEq, Eq)]
enum CtxAct {
    Prev,
    Next,
    Fit,
    Actual,
    RotL,
    RotR,
    FlipH,
    FlipV,
    Crop,
    Resize,
    SaveAs,
    CopyImg,
    CopyPath,
    Reveal,
    Delete,
}

/// 右键菜单状态：弹出时的鼠标位置（窗口坐标）。
#[derive(Clone, Copy)]
struct CtxMenu {
    pos: Pos2,
}

const CTX_W: f32 = 220.0;
const CTX_ITEM_H: f32 = 30.0;

pub struct Args {
    pub open: Option<PathBuf>,
    pub bench_out: Option<PathBuf>,
    pub bench_files: Vec<PathBuf>,
    pub bench2_out: Option<PathBuf>,
    pub bench2_files: Vec<PathBuf>,
    pub shot_dir: Option<PathBuf>,
    /// `--shot-cat <n>`：最后一张设置页截图打开的分类（默认 1 = 文件关联）
    pub shot_cat: Option<usize>,
    /// `--mem <out.json> <图片...>`：内存自检（见 memprobe.rs）
    pub mem_out: Option<PathBuf>,
    pub mem_files: Vec<PathBuf>,
    /// `--assoc-dialog`：安装完成后直接打开默认应用设置引导卡片
    pub assoc_prompt: bool,
}

/// 界面模式：看图 / 裁切。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    View,
    Crop,
}

/// 裁切比例预设。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ratio {
    Free,
    R1x1,
    R4x3,
    R16x9,
}

impl Ratio {
    fn label(&self) -> &'static str {
        match self {
            Ratio::Free => "自由",
            Ratio::R1x1 => "1:1",
            Ratio::R4x3 => "4:3",
            Ratio::R16x9 => "16:9",
        }
    }
    /// 目标宽高比（宽/高）；自由返回 None。
    fn value(&self) -> Option<f32> {
        match self {
            Ratio::Free => None,
            Ratio::R1x1 => Some(1.0),
            Ratio::R4x3 => Some(4.0 / 3.0),
            Ratio::R16x9 => Some(16.0 / 9.0),
        }
    }
}

/// 裁切框的 8 个手柄 + 整体移动。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Handle {
    Nw,
    N,
    Ne,
    E,
    Se,
    S,
    Sw,
    W,
    Move,
}

#[derive(Clone, Copy)]
struct CropDrag {
    handle: Option<Handle>,
    /// 起手时的指针位置（图像坐标）
    start_ptr: (f32, f32),
    start_rect: (f32, f32, f32, f32),
}

struct CropState {
    /// (x, y, w, h)，图像像素坐标
    rect: (f32, f32, f32, f32),
    ratio: Ratio,
    drag: Option<CropDrag>,
}

/// 改尺寸对话框状态。
struct ResizeDlg {
    w: u32,
    h: u32,
    lock: bool,
    percent: f32,
    filter: Filter,
}

/// 另存为对话框状态。
struct SaveDlg {
    fmt: usize,
    quality: u8,
    keep_exif: bool,
    keep_icc: bool,
    dir: String,
    name: String,
}

/// 缩略图缓存（虚拟化：只为可视行请求解码）。
#[derive(Default)]
struct Thumbs {
    cache: HashMap<usize, egui::TextureHandle>,
    /// 已退役的贴图：至少多留一帧再释放。
    /// 同一帧里刚提交过 painter.image(tex) 的贴图不能被 drop —— egui 会在这一帧的
    /// render 里销毁它，wgpu 提交时校验失败直接 panic（Tab 画廊点选闪退就是这么来的）。
    retired: Vec<egui::TextureHandle>,
    pending: HashSet<usize>,
    decoded_total: u32,
    files_len: usize,
    /// 打开画廊时把当前项滚到可见位置，只滚一次
    need_scroll: bool,
    tx: Option<Sender<usize>>,
    rx: Option<Receiver<(usize, u32, u32, Vec<u8>)>>,
}

impl Thumbs {
    fn reset(
        &mut self,
        files: &[PathBuf],
        ctx: Option<egui::Context>,
        plugin_enabled: HashMap<String, bool>,
    ) {
        // 不直接 clear：把旧贴图移进 retired，下一帧 pump() 开头再释放
        self.retired.extend(self.cache.drain().map(|(_, t)| t));
        self.pending.clear();
        self.decoded_total = 0;
        self.need_scroll = true;
        self.files_len = files.len();
        self.tx = None;
        self.rx = None;
        if files.is_empty() {
            return;
        }
        let (req_tx, req_rx) = channel::<usize>();
        let (img_tx, img_rx) = channel::<(usize, u32, u32, Vec<u8>)>();
        let list = files.to_vec();
        std::thread::Builder::new()
            .name("thumbs-on-demand".into())
            .spawn(move || {
                // 缩略图线程独立加载插件宿主，按当前设置应用插件开关（PSD/PSB 等走插件解码）。
                let host = PluginHost::load_all(|id, d| *plugin_enabled.get(id).unwrap_or(&d));
                while let Ok(i) = req_rx.recv() {
                    let Some(p) = list.get(i) else { continue };
                    if let Some((w, h, bgra)) = decode::decode_thumb_with_host(&host, p, 160) {
                        if img_tx.send((i, w, h, bgra)).is_err() {
                            return;
                        }
                        if let Some(c) = &ctx {
                            c.request_repaint();
                        }
                    }
                }
            })
            .ok();
        self.tx = Some(req_tx);
        self.rx = Some(img_rx);
    }

    fn request(&mut self, i: usize) {
        if self.cache.contains_key(&i) || self.pending.contains(&i) {
            return;
        }
        if let Some(tx) = &self.tx {
            if tx.send(i).is_ok() {
                self.pending.insert(i);
            }
        }
    }

    /// 收取解码结果；返回是否有新缩略图可用。
    fn pump(&mut self, ctx: &egui::Context) -> bool {
        // 上一帧已提交完毕，这里释放退役贴图是安全的
        self.retired.clear();
        let mut got = false;
        if let Some(rx) = &self.rx {
            while let Ok((i, w, h, bgra)) = rx.try_recv() {
                self.pending.remove(&i);
                self.decoded_total += 1;
                let mut rgba = Vec::with_capacity(bgra.len());
                for p in bgra.chunks_exact(4) {
                    rgba.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
                }
                let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                let tex = ctx.load_texture(format!("thumb{i}"), img, egui::TextureOptions::LINEAR);
                self.cache.insert(i, tex);
                got = true;
            }
        }
        got
    }

    fn count(&self) -> usize {
        self.cache.len()
    }
}

enum LoadMsg {
    /// P2：大图首屏低分辨率代理图（映射整图仍在后台解码，收到后自动替换为高清）。
    Proxy(Box<(PathBuf, Decoded)>),
    Ok(Box<(PathBuf, Decoded, Option<String>)>),
    Err(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Fit,
    OneToOne,
    Rotate,
    Flip,
    Crop,
    Resize,
    SaveAs,
    Slideshow,
    Prev,
    Next,
    // 裁切页内部动作
    RotL,
    RotR,
    FlipH,
    FlipV,
    Reset,
}

struct ToolItem {
    act: Act,
    icon: Icon,
    label: &'static str,
    hint: &'static str,
    enabled: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Icon {
    Grid,
    Fit,
    Ratio,
    Rotate,
    RotateCcw,
    Flip,
    FlipV,
    Reset,
    Crop,
    Resize,
    SaveAs,
    Play,
    Prev,
    Next,
    Gear,
}

enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    Available,
    Error(String),
    Downloading { downloaded: u64, total: Option<u64> },
    Downloaded(PathBuf),
    DownloadFailed(String),
}

struct UpdateUi {
    status: UpdateStatus,
    info: Option<UpdateInfo>,
    rx: Option<Receiver<UpdateEvent>>,
}

impl Default for UpdateUi {
    fn default() -> Self {
        Self { status: UpdateStatus::Idle, info: None, rx: None }
    }
}

pub struct App {
    settings: Settings,
    theme: Theme,
    plugins: PluginHost,
    rs: egui_wgpu::RenderState,
    pool: render::SharedPool,
    worker: Option<TileWorker>,
    doc: Option<Arc<Doc>>,
    cam: Camera,
    files: Vec<PathBuf>,
    index: usize,
    frame_no: u64,
    maximized: bool,

    load_rx: Option<Receiver<LoadMsg>>,
    load_t0: Option<Instant>,
    loading_big: bool,
    /// 当前显示的文档是否为大图首屏代理图（等待后台全分辨率映射图替换）。
    proxy_pending: bool,
    full_quality_at: Option<Instant>,

    show_settings: bool,
    settings_cat: usize,
    wizard: Option<usize>,
    show_thumbs: bool,
    /// Tab 按住状态：(按下时刻, 按下前画廊是否已可见)。按住=临时显示，松开即收起；点按=开关切换。
    tab_hold: Option<(Instant, bool)>,
    thumb_sel: usize,
    thumbs: Thumbs,
    /// 超窗小地图的整图缩略贴图（与当前 doc 绑定，换图/编辑后清空重建）
    minimap: Option<egui::TextureHandle>,
    /// 上一次画布单击的 (时间, 位置)，用于自建双击判定。
    last_click: Option<(Instant, egui::Pos2)>,

    // ---- 第二阶段：编辑状态 ----
    /// 原始（显示方向）像素，编辑永远从它重放，保证撤销能回到原始状态。
    base: Option<(u32, u32, Arc<Vec<u8>>)>,
    /// 已施加的编辑操作（按顺序）。
    ops: Vec<Op>,
    /// 被撤销的操作，供重做。
    redo: Vec<Op>,
    /// 当前工作图像（base + ops 的结果）。
    work: Option<Work>,
    mode: Mode,
    crop: CropState,
    resize_dlg: Option<ResizeDlg>,
    save_dlg: Option<SaveDlg>,
    /// 右键菜单（查看图片时弹出）
    ctx_menu: Option<CtxMenu>,
    /// 删除到回收站的二次确认
    confirm_delete: Option<PathBuf>,
    /// 是否处于全屏
    fullscreen: bool,
    /// 是否处于「适应窗口」模式：画布尺寸变化（窗口缩放 / 最大化还原 / 全屏切换）时自动重新 fit 居中
    fit_mode: bool,
    /// 缩放窗口期间冻结的瓦片级别（从变化前的级别开始），避免拖动过程中级别切换导致空白
    resize_level: Option<u32>,
    /// 上一帧实际绘制的瓦片级别
    last_level: Option<u32>,
    /// 「跟随系统」时轮询 Windows 应用主题的计时
    theme_tick: Instant,
    /// 标题栏可拖动区右边界（客户区 points，由 `title_bar()` 每帧按实际按钮布局上报给原生命中测试）
    title_drag_right: f32,
    /// 应用图标贴图（按尺寸分档）
    icon_tex: Vec<(u32, egui::TextureHandle)>,

    error: Option<(String, Instant)>,
    canvas: Rect,
    ui_ctx: Option<egui::Context>,
    first_frame_done: bool,

    bench: Option<Bench>,
    bench_files: Vec<PathBuf>,
    bench_step: u8,
    bench2: Option<Bench2>,
    bench2_files: Vec<PathBuf>,
    bench2_step: u8,
    pan_frames: Vec<f32>,
    pan_last: Instant,
    switch_t0: Option<Instant>,

    shot_dir: Option<PathBuf>,
    shot_cat: Option<usize>,
    shot_step: u8,
    shot_at: Option<Instant>,
    dbg_key: u32,
    dbg_at: Instant,
    shot_pending: bool,
    shot_armed: bool,
    /// 内存自检的切图采样状态机（`--mem` 才为 Some）
    mem: Option<crate::memprobe::MemRun>,
    /// 当前环境是否支持玻璃效果（系统版本 / DWM / 远程桌面 + 图形后端透明合成）。
    glass_possible: bool,
    /// 玻璃效果当前是否生效（设置开启且环境支持）。
    glass_on: bool,
    /// 玻璃不可用时的原因（设置页提示用）。
    glass_note: Option<&'static str>,
    /// 最近一次写入 settings 的普通窗口尺寸（逻辑 points），用于去重。
    win_saved_size: [f32; 2],
    /// 普通窗口尺寸变化后的待保存时刻；连续缩放时不断刷新，避免频繁写盘。
    win_size_dirty_at: Option<Instant>,
    /// 上一帧看到的窗口尺寸（点）
    win_size: [f32; 2],
    /// 最近一次窗口尺寸变化的时刻（缩放节流用）
    resize_t: Option<Instant>,
    /// 帧间隔采样（`PICVIEWER_FRAME_LOG=1` 时写日志，排查拖动/缩放卡顿）
    perf_last: Option<Instant>,
    perf_dts: Vec<f64>,
    /// 延迟实验采样（`PICVIEWER_LATENCY_LOG=<文件>` 时每 500ms 写一行：帧率、帧间隔、鼠标消息排队延迟）
    latency_log: Option<std::io::BufWriter<std::fs::File>>,
    lat_t0: Instant,
    lat_win_start: Instant,
    lat_last: Instant,
    lat_frames: u64,
    lat_sum_ms: f64,
    lat_max_ms: f64,
    /// 设置「关于」页的更新检查 / 下载状态
    upd: UpdateUi,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, args: Args) -> Self {
        crate::memprobe::stage("App::new 入口（窗口/wgpu device 已创建）");
        // 原生窗口拖动 / 边缘缩放：子类化主窗口 WndProc 处理 WM_NCHITTEST
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = cc.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    crate::wndhook::install(w.hwnd.get() as isize);
                }
            }
        }
        setup_fonts(&cc.egui_ctx);
        crate::memprobe::stage("setup_fonts 之后");
        let mut settings = Settings::load();
        if args.assoc_prompt {
            // 安装器勾选「设为默认图片查看器」时：勾选全部支持的图片格式，直接显示默认应用引导卡片
            settings.assoc_exts = crate::assoc::all_exts();
            let _ = settings.save();
        }
        let host = PluginHost::load_all(|id, d| settings.plugin_on(id, d));
        crate::memprobe::stage("插件加载之后");
        let rs = cc
            .wgpu_render_state
            .clone()
            .expect("需要 wgpu 后端（eframe 的 wgpu feature）");
        // 玻璃效果能力探测：系统（版本 / DWM / 非远程桌面）+ 当前图形后端是否能透明合成。
        let hwnd = crate::wndhook::hwnd();
        let gpu_backend = rs.adapter.get_info().backend;
        let transparent_ok = crate::glass::probe_transparent_surface(hwnd, gpu_backend);
        let plat = crate::glass::platform_support();
        let glass_possible = plat.is_ok() && transparent_ok;
        let glass_note: Option<&'static str> = if !transparent_ok {
            Some("当前图形后端不支持透明合成，已保持普通背景")
        } else {
            plat.err()
        };
        let glass_on = settings.glass && glass_possible;
        let saved_win = [settings.window_w, settings.window_h];
        let theme = Theme::of_glass(ThemeMode::parse(&settings.theme_str), glass_on);
        theme.apply(&cc.egui_ctx);
        let pool_obj = TilePool::new(&rs.device, rs.target_format, settings.cache_mb);
        crate::memprobe::stage("TilePool::new 之后");
        let bgl = pool_obj.bgl();
        let res = RenderRes::new(&rs, bgl);
        rs.renderer.write().callback_resources.insert(res);
        crate::memprobe::stage("RenderRes::new 之后");
        let pool: render::SharedPool = Arc::new(Mutex::new(pool_obj));

        let mut bench = None;
        let mut bench2 = None;
        let mut open = args.open.clone();
        let mut mem = None;
        if let Some(out) = args.mem_out.clone() {
            mem = Some(crate::memprobe::MemRun::new(out, args.mem_files.clone(), 1500));
            if let Some(f) = args.mem_files.first() {
                open = Some(f.clone());
            }
        }
        if let Some(out) = args.bench_out.clone() {
            bench = Some(Bench::new(out));
            if let Some(f) = args.bench_files.first() {
                open = Some(f.clone());
            }
        }
        if let Some(out) = args.bench2_out.clone() {
            bench2 = Some(Bench2::new(out));
            if let Some(f) = args.bench2_files.first() {
                open = Some(f.clone());
            }
        }
        let mut files = Vec::new();
        let mut index = 0usize;
        if let Some(p) = &open {
            files = scan_dir(p);
            index = files.iter().position(|f| f == p).unwrap_or(0);
        }
        let wizard = if args.assoc_prompt {
            Some(1)
        } else if settings.first_run_done {
            None
        } else {
            Some(0)
        };

        let mut app = Self {
            settings,
            theme,
            plugins: host,
            rs,
            pool,
            worker: None,
            doc: None,
            cam: Camera { offset: [0.0, 0.0], zoom: 1.0 },
            files,
            index,
            frame_no: 0,
            maximized: false,
            load_rx: None,
            load_t0: None,
            loading_big: false,
            proxy_pending: false,
            full_quality_at: None,
            show_settings: false,
            settings_cat: 0,
            wizard,
            show_thumbs: false,
            tab_hold: None,
            thumb_sel: 0,
            last_click: None,
            thumbs: Thumbs::default(),
            minimap: None,
            base: None,
            ops: Vec::new(),
            redo: Vec::new(),
            work: None,
            mode: Mode::View,
            crop: CropState { rect: (0.0, 0.0, 1.0, 1.0), ratio: Ratio::Free, drag: None },
            resize_dlg: None,
            save_dlg: None,
            ctx_menu: None,
            confirm_delete: None,
            fullscreen: false,
            fit_mode: false,
            resize_level: None,
            last_level: None,
            theme_tick: Instant::now(),
            title_drag_right: 0.0,
            icon_tex: make_icon_textures(&cc.egui_ctx),
            error: None,
            canvas: Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0)),
            ui_ctx: None,
            first_frame_done: false,
            bench,
            bench_files: args.bench_files,
            bench_step: 0,
            bench2,
            bench2_files: args.bench2_files.clone(),
            bench2_step: 0,
            pan_frames: Vec::new(),
            pan_last: Instant::now(),
            switch_t0: None,
            shot_dir: args.shot_dir,
            shot_cat: args.shot_cat,
            shot_step: 0,
            shot_at: None,
            dbg_key: 0,
            dbg_at: Instant::now(),
            shot_pending: false,
            shot_armed: false,
            mem,
            glass_possible,
            glass_on,
            glass_note,
            win_saved_size: saved_win,
            win_size_dirty_at: None,
            win_size: [0.0, 0.0],
            resize_t: None,
            perf_last: None,
            perf_dts: Vec::new(),
            latency_log: None,
            lat_t0: Instant::now(),
            lat_win_start: Instant::now(),
            lat_last: Instant::now(),
            lat_frames: 0,
            lat_sum_ms: 0.0,
            lat_max_ms: 0.0,
            upd: UpdateUi::default(),
        };
        {
            let gi = app.rs.adapter.get_info();
            crate::log_line(&format!(
                "[gpu] backend={:?} name={:?} driver={:?}",
                gi.backend, gi.name, gi.driver_info
            ));
        }
        {
            // 无论开关都调用：关闭时清掉 winit 透明窗口遗留的 Dwm blur-behind，
            // 避免 DComp 不透明画面下仍被 DWM 透出桌面。
            let applied = crate::glass::apply(hwnd, app.glass_on, app.theme.is_light());
            crate::log_line(&format!(
                "[glass] requested={} effective={} possible={} applied={} backend={:?} build={} light={} note={:?}",
                app.settings.glass,
                app.glass_on,
                app.glass_possible,
                applied,
                gpu_backend,
                crate::glass::build_number(),
                app.theme.is_light(),
                app.glass_note
            ));
        }
        if let Ok(p) = std::env::var("PICVIEWER_LATENCY_LOG") {
            if !p.is_empty() {
                if let Ok(f) = std::fs::File::create(&p) {
                    use std::io::Write as _;
                    let mut w = std::io::BufWriter::new(f);
                    let _ = writeln!(
                        w,
                        "# t_ms wall_ms frames fps avg_dt_ms max_dt_ms msg_n msg_avg_ms msg_max_ms msg_b0_le2 msg_b1_le5 msg_b2_le10 msg_b3_le16 msg_b4_le33 msg_b5_gt33"
                    );
                    let _ = w.flush();
                    app.latency_log = Some(w);
                }
            }
        }
        if app.mem.is_some() {
            // 自检模式不弹首次引导，避免界面状态影响采样
            app.wizard = None;
        }
        if app.shot_dir.is_some() {
            // 截图模式不弹首次引导，保证画面干净
            app.wizard = None;
            // 起始计时给上，否则 shot_step 的「等 500ms」永远不成立
            app.shot_at = Some(Instant::now());
        }
        if let Some(p) = open {
            app.open_path(p);
        }
        crate::budget::cleanup_stale_cache();
        app
    }

    /// 延迟实验采样：每 500ms 写一行帧率 / 帧间隔 / 鼠标消息排队延迟（仅 `PICVIEWER_LATENCY_LOG` 开启时）。
    fn latency_tick(&mut self) {
        if self.latency_log.is_none() {
            return;
        }
        let now = Instant::now();
        if self.frame_no > 1 {
            let dt = now.duration_since(self.lat_last).as_secs_f64() * 1000.0;
            if dt < 2000.0 {
                self.lat_frames += 1;
                self.lat_sum_ms += dt;
                if dt > self.lat_max_ms {
                    self.lat_max_ms = dt;
                }
            }
        }
        self.lat_last = now;
        let win_ms = now.duration_since(self.lat_win_start).as_secs_f64() * 1000.0;
        if win_ms < 500.0 {
            return;
        }
        let (mn, mavg, mmax, mb) = crate::wndhook::take_msg_latency();
        let frames = self.lat_frames;
        let fps = if win_ms > 0.0 { frames as f64 * 1000.0 / win_ms } else { 0.0 };
        let avg = if frames > 0 { self.lat_sum_ms / frames as f64 } else { 0.0 };
        let t_ms = now.duration_since(self.lat_t0).as_secs_f64() * 1000.0;
        let wall_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        if let Some(f) = self.latency_log.as_mut() {
            use std::io::Write as _;
            let _ = writeln!(
                f,
                "{:.0} {} {} {:.1} {:.2} {:.2} {} {:.2} {:.2} {} {} {} {} {} {}",
                t_ms, wall_ms, frames, fps, avg, self.lat_max_ms, mn, mavg, mmax, mb[0], mb[1], mb[2], mb[3], mb[4], mb[5]
            );
            let _ = f.flush();
        }
        self.lat_win_start = now;
        self.lat_frames = 0;
        self.lat_sum_ms = 0.0;
        self.lat_max_ms = 0.0;
    }

    fn pool(&self) -> MutexGuard<'_, TilePool> {
        self.pool.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 窗口是否刚刚改过尺寸（距上次尺寸变化不足节流窗口）——期间暂停请求新瓦片、
    /// 控制每帧收取的瓦片数，避免边拖边缩时每帧都在造纹理导致掉帧。
    fn resizing(&self) -> bool {
        match self.resize_t {
            Some(t) => (t.elapsed().as_millis() as u64) < resize_debounce_ms(),
            None => false,
        }
    }

    fn theme_pref(&self) -> ThemeMode {
        ThemeMode::parse(&self.settings.theme_str)
    }

    /// 切换主题选项：立即生效并写盘。
    fn set_theme_pref(&mut self, ctx: &egui::Context, pref: ThemeMode) {
        self.settings.theme_str = pref.as_str().to_string();
        self.theme = Theme::of_glass(pref, self.glass_theme_on());
        self.theme.apply(ctx);
        if self.glass_theme_on() {
            let _ = crate::glass::apply(crate::wndhook::hwnd(), true, self.theme.is_light());
        }
        let _ = self.settings.save();
        ctx.request_repaint();
    }

    /// 「跟随系统」时定期重读 Windows 应用主题，系统切换浅色 / 深色后界面跟着变。
    fn poll_system_theme(&mut self, ctx: &egui::Context) {
        if self.theme_pref() != ThemeMode::System || self.theme_tick.elapsed().as_millis() < 1500 {
            return;
        }
        self.theme_tick = Instant::now();
        let t = Theme::of_glass(ThemeMode::System, self.glass_theme_on());
        if t.mode != self.theme.mode {
            self.theme = t;
            self.theme.apply(ctx);
            if self.glass_theme_on() {
                let _ = crate::glass::apply(crate::wndhook::hwnd(), true, self.theme.is_light());
            }
            ctx.request_repaint();
        }
    }

    /// 打开 / 关闭玻璃效果：持久化并立即生效（主题配色与 DWM / SWCA 一起切换）。
    fn set_glass(&mut self, ctx: &egui::Context, on: bool) {
        let want = on && self.glass_possible;
        self.settings.glass = on;
        let _ = self.settings.save();
        if want != self.glass_on || (on && !want) {
            self.glass_on = want;
            // 全屏时主窗口保持普通实底（不透明），退出全屏后再恢复玻璃。
            let applied = crate::glass::apply(
                crate::wndhook::hwnd(),
                want && !self.fullscreen,
                ThemeMode::parse(&self.settings.theme_str).resolve() == ThemeMode::Light,
            );
            crate::log_line(&format!("[glass] toggle want={} effective={} applied={}", on, want, applied));
        }
        let pref = self.theme_pref();
        self.theme = Theme::of_glass(pref, self.glass_theme_on());
        self.theme.apply(ctx);
        ctx.request_repaint();
    }

    /// 当前是否应使用半透明玻璃主题（玻璃开启且不在全屏）。
    fn glass_theme_on(&self) -> bool {
        self.glass_on && !self.fullscreen
    }

    /// 每帧跟踪普通窗口尺寸（排除全屏 / 最大化 / 最小化），稳定 700ms 后写盘一次；
    /// 退出时 `on_exit` 还会兜底保存一次。拖动 / 缩放模态循环期间不写盘。
    fn window_size_tick(&mut self, ctx: &egui::Context, size_changed: bool) {
        const MIN_W: f32 = 560.0;
        const MIN_H: f32 = 420.0;
        let sz = ctx.screen_rect().size();
        if sz.x < MIN_W - 0.5 || sz.y < MIN_H - 0.5 {
            return;
        }
        let is_normal = !self.fullscreen
            && !crate::wndhook::is_zoomed()
            && !ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if !is_normal {
            self.win_size_dirty_at = None;
            return;
        }
        let differs = (sz.x - self.win_saved_size[0]).abs() > 0.5
            || (sz.y - self.win_saved_size[1]).abs() > 0.5;
        if !differs {
            self.win_size_dirty_at = None;
            return;
        }
        let now = Instant::now();
        // 拖动 / 实时缩放中尺寸每帧都变：只刷新去抖时刻，不写盘。
        if size_changed || self.win_size_dirty_at.is_none() {
            self.win_size_dirty_at = Some(now);
            ctx.request_repaint_after(std::time::Duration::from_millis(760));
            return;
        }
        let elapsed_ms = self.win_size_dirty_at.map(|t| now.saturating_duration_since(t).as_millis()).unwrap_or(0);
        if elapsed_ms >= 700 && !crate::wndhook::in_size_move() {
            let w = sz.x.round();
            let h = sz.y.round();
            self.settings.window_w = w;
            self.settings.window_h = h;
            let _ = self.settings.save();
            self.win_saved_size = [w, h];
            self.win_size_dirty_at = None;
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
    }

    /// 退出兜底：把当前普通窗口尺寸写入 settings（全屏 / 最大化时不覆盖已保存的普通尺寸）。
    fn save_window_size_on_exit(&mut self) {
        if self.fullscreen || crate::wndhook::is_zoomed() {
            return;
        }
        let sz = &self.win_size;
        if sz[0] < 560.0 || sz[1] < 420.0 {
            return;
        }
        let w = sz[0].round();
        let h = sz[1].round();
        if (w - self.win_saved_size[0]).abs() <= 0.5 && (h - self.win_saved_size[1]).abs() <= 0.5 {
            return;
        }
        // 重新读一次配置再写尺寸，避免覆盖退出前刚改过的其它设置。
        let mut s = Settings::load();
        s.window_w = w;
        s.window_h = h;
        let _ = s.save();
    }

    /// 按「显示点数 × 缩放」挑最接近的一档图标贴图。
    fn pick_icon_tex(&self, want_pt: f32, ppp: f32) -> Option<&egui::TextureHandle> {
        let want_px = want_pt * ppp;
        self.icon_tex
            .iter()
            .min_by(|a, b| {
                let da = (a.0 as f32 - want_px).abs();
                let db = (b.0 as f32 - want_px).abs();
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(_, t)| t)
    }

    fn open_path(&mut self, path: PathBuf) {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        self.loading_big = false;
        self.proxy_pending = false;
        let handled_by_plugin = self.plugins.has_decoder_for_ext(&ext);
        if handled_by_plugin && self.plugins.decoder_for_ext(&ext).is_none() {
            self.error = Some((
                format!(
                    "处理 .{ext} 的解码插件已被关闭，请在 设置 → 插件 中开启后重试"
                ),
                Instant::now(),
            ));
            self.load_rx = None;
            return;
        }
        if !handled_by_plugin && decode::is_plugin_only_ext(&ext) {
            self.error = Some((
                "未找到 PSD/PSB 解码插件（plugins\\psd_decoder），请重新安装或检查插件目录"
                    .to_string(),
                Instant::now(),
            ));
            self.load_rx = None;
            return;
        }

        // P0：解码前只读文件头，先检查像素上限、内存余量与临时磁盘空间。
        let mut opts = DecodeOptions::limited(self.settings.max_decode_mp, false);
        if let Some(meta) = decode::probe_file_with_host(&self.plugins, &path) {
            let current_bytes = self
                .doc
                .as_ref()
                .map(|d| d.pixels.len() as u64)
                .unwrap_or(0);
            match crate::budget::plan(
                meta.width,
                meta.height,
                self.settings.max_decode_mp,
                current_bytes,
                meta.mapped_capable,
            ) {
                Ok(plan) => {
                    opts.use_mapped = plan.use_mapped;
                    self.loading_big = plan.use_mapped;
                    if plan.release_old_first {
                        self.release_current_doc();
                    }
                }
                Err(e) => {
                    self.error = Some((e.to_string(), Instant::now()));
                    self.load_rx = None;
                    return;
                }
            }
        }

        let (tx, rx) = channel::<LoadMsg>();
        if handled_by_plugin {
            let p = path.clone();
            let enabled = self.settings.plugin_enabled.clone();
            let ext_for_thread = ext.clone();
            std::thread::Builder::new()
                .name("plugin-decode".into())
                .spawn(move || {
                    let host = PluginHost::load_all(|id, d| *enabled.get(id).unwrap_or(&d));
                    let plugin_id =
                        host.decoder_for_ext(&ext_for_thread).map(|pl| pl.manifest.id.clone());
                    let msg = match decode::decode_file_with_host_opts(&host, &p, opts) {
                        Ok(d) => LoadMsg::Ok(Box::new((p, d, plugin_id))),
                        Err(e) => LoadMsg::Err(e),
                    };
                    let _ = tx.send(msg);
                })
                .ok();
        } else {
            let p = path.clone();
            std::thread::Builder::new()
                .name("wic-decode".into())
                .spawn(move || {
                    // P2：大图先发一张低分辨率代理图让首屏尽快可见，再继续映射解码全分辨率。
                    if opts.use_mapped {
                        if let Ok(proxy) = decode::decode_proxy_wic(&p, 2560) {
                            if tx.send(LoadMsg::Proxy(Box::new((p.clone(), proxy)))).is_err() {
                                return;
                            }
                        }
                    }
                    let msg = match decode::decode_file_with_options(&p, opts) {
                        Ok(d) => LoadMsg::Ok(Box::new((p, d, None))),
                        Err(e) => LoadMsg::Err(e),
                    };
                    let _ = tx.send(msg);
                })
                .ok();
        }
        self.load_rx = Some(rx);
        self.load_t0 = Some(Instant::now());
        self.files = scan_dir(&path);
        self.index = self.files.iter().position(|f| f == &path).unwrap_or(0);
        self.full_quality_at = None;
        self.reset_edit();
        let files = self.files.clone();
        let ctx = self.ui_ctx.clone();
        self.thumbs.reset(&files, ctx, self.settings.plugin_enabled.clone());
    }

    /// 解码前释放当前图片及其编辑基线、瓦片纹理，给新图腾出内存。
    fn release_current_doc(&mut self) {
        self.load_rx = None;
        self.proxy_pending = false;
        self.worker = None;
        self.doc = None;
        self.reset_edit();
        self.pool().clear();
        self.minimap = None;
    }

    /// 切图/重开时清空编辑状态（不保存任何中间结果，符合「永不覆盖原图」）。
    fn reset_edit(&mut self) {
        self.base = None;
        self.ops.clear();
        self.redo.clear();
        self.work = None;
        self.mode = Mode::View;
        self.crop.drag = None;
        self.crop.ratio = Ratio::Free;
        self.resize_dlg = None;
        self.save_dlg = None;
    }

    /// 安装 P2 首屏代理图：仅替换显示文档，不结束本次加载（load_rx 保留，高清解码完成后替换）。
    fn install_proxy(&mut self, path: PathBuf, dec: Decoded) {
        // 若当前已经是同一文件的完整图，就不再用代理图倒退。
        if self.doc.as_ref().is_some_and(|d| d.path == path && d.pixels.len() >= dec.pixels.len()) {
            return;
        }
        let file_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let (dw, dh) = Doc::display_dims(dec.src_w, dec.src_h, dec.orientation);
        let has_alpha = match dec.has_alpha_hint {
            Some(false) => false,
            Some(true) => crate::tiler::has_transparency(dec.pixels.as_slice()),
            None => crate::tiler::has_transparency(dec.pixels.as_slice()),
        };
        let doc = Arc::new(Doc {
            path,
            src_w: dec.src_w,
            src_h: dec.src_h,
            orientation: dec.orientation,
            width: dw,
            height: dh,
            pixels: dec.pixels,
            decode_ms: dec.decode_ms,
            file_bytes,
            from_plugin: None,
            has_alpha,
        });
        self.pool().clear();
        let (cw, ch) = (self.canvas.width(), self.canvas.height());
        let fit = self.settings.fit_on_open || cw < 1.0 || ch < 1.0;
        self.cam = if fit {
            Camera::fit(dw, dh, self.fit_area())
        } else {
            Camera { offset: [(cw - dw as f32) * 0.5, (ch - dh as f32) * 0.5], zoom: 1.0 }
        };
        self.fit_mode = fit;
        self.last_level = None;
        self.resize_level = None;
        self.minimap = None;
        self.worker = Some(TileWorker::new(doc.clone()));
        self.doc = Some(doc);
        self.proxy_pending = true;
        self.full_quality_at = None;
    }

    fn install_doc(&mut self, path: PathBuf, dec: Decoded, plugin: Option<String>) {
        let max_px = self.settings.max_decode_mp as u64 * 1_000_000;
        if (dec.src_w as u64) * (dec.src_h as u64) > max_px {
            self.error = Some((
                format!(
                    "这张图超过 {} MP 上限，先不打开（可在设置里调）",
                    self.settings.max_decode_mp
                ),
                Instant::now(),
            ));
            self.load_rx = None;
            self.loading_big = false;
            self.proxy_pending = false;
            return;
        }
        let file_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let (dw, dh) = Doc::display_dims(dec.src_w, dec.src_h, dec.orientation);
        let has_alpha = match dec.has_alpha_hint {
            Some(false) => false,
            Some(true) => {
                // 映射大图不预扫描整幅缓冲，避免把 1GB+ 临时页全部读入；按有 alpha 处理。
                dec.pixels.is_mapped()
                    || crate::tiler::has_transparency(dec.pixels.as_slice())
            }
            None => {
                dec.pixels.is_mapped()
                    || crate::tiler::has_transparency(dec.pixels.as_slice())
            }
        };
        let doc = Arc::new(Doc {
            path,
            src_w: dec.src_w,
            src_h: dec.src_h,
            orientation: dec.orientation,
            width: dw,
            height: dh,
            pixels: dec.pixels,
            decode_ms: dec.decode_ms,
            file_bytes,
            from_plugin: plugin,
            has_alpha,
        });
        let keep_proxy_cam = if self.proxy_pending {
            self.doc.as_ref().and_then(|old| {
                (old.path == doc.path && old.pixels.len() < doc.pixels.len())
                    .then_some((old.width as f32, old.height as f32, self.cam, self.fit_mode))
            })
        } else {
            None
        };
        self.pool().clear();
        // 「打开时自动适应窗口」：开 = 等比放大/缩小到完整显示（不超过 100%）并跟随窗口尺寸；关 = 100% 居中
        let (cw, ch) = (self.canvas.width(), self.canvas.height());
        let fit = self.settings.fit_on_open || cw < 1.0 || ch < 1.0;
        if let Some((old_w, _old_h, old_cam, false)) = keep_proxy_cam {
            // 用户在代理图阶段已缩放/平移：按像素尺寸比例映射到全分辨率，保持画面位置不跳动。
            let k = (dw as f32 / old_w).max(0.001);
            self.cam = Camera { offset: old_cam.offset, zoom: old_cam.zoom / k };
            self.fit_mode = false;
        } else {
            self.cam = if fit {
                Camera::fit(dw, dh, self.fit_area())
            } else {
                Camera {
                    offset: [(cw - dw as f32) * 0.5, (ch - dh as f32) * 0.5],
                    zoom: 1.0,
                }
            };
            self.fit_mode = fit;
        }
        self.last_level = None;
        self.resize_level = None;
        self.minimap = None;
        self.worker = Some(TileWorker::new(doc.clone()));
        self.doc = Some(doc);
        self.load_rx = None;
        self.loading_big = false;
        self.proxy_pending = false;
        self.full_quality_at = None;
    }

    /// 「适应窗口」的可用区域（画布局部坐标 [x0, y0, w, h]）。
    /// 左右各留 24、上留 16、下留 100（给底部工具条与状态行）——四周留白对称，图像在区域内居中。
    fn fit_area(&self) -> [f32; 4] {
        let w = self.canvas.width();
        let h = self.canvas.height();
        // 全屏时标题栏 / 工具条 / 状态行全部隐藏，画布按整屏计算适应区域
        if self.fullscreen {
            return [0.0, 0.0, w.max(64.0), h.max(64.0)];
        }
        let mx = 24.0f32.min((w * 0.06).max(0.0));
        let top = 16.0f32.min((h * 0.04).max(0.0));
        let bottom = 100.0f32.min((h * 0.22).max(0.0));
        [mx, top, (w - 2.0 * mx).max(64.0), (h - top - bottom).max(64.0)]
    }

    /// 按当前画布把图片切到「适应窗口」并居中，记为适应窗口模式（之后画布变化自动跟着 fit）。
    fn fit_camera(&mut self) {
        if let Some(d) = &self.doc {
            self.cam = Camera::fit(d.width, d.height, self.fit_area());
            self.fit_mode = true;
        }
    }

    /// 把手动缩放 / 平移的视图夹回新画布范围：某方向图片小于画布就居中，大于画布则不允许露出空白。
    fn clamp_camera_to_canvas(&mut self) {
        let Some(d) = &self.doc else { return };
        let cw = self.canvas.width();
        let ch = self.canvas.height();
        if cw <= 1.0 || ch <= 1.0 {
            return;
        }
        let iw = d.width as f32 * self.cam.zoom;
        let ih = d.height as f32 * self.cam.zoom;
        if iw <= cw {
            self.cam.offset[0] = (cw - iw) * 0.5;
        } else {
            self.cam.offset[0] = self.cam.offset[0].clamp(cw - iw, 0.0);
        }
        if ih <= ch {
            self.cam.offset[1] = (ch - ih) * 0.5;
        } else {
            self.cam.offset[1] = self.cam.offset[1].clamp(ch - ih, 0.0);
        }
    }

    /// 画布尺寸变化（拖动窗口边缘 / 最大化还原 / 全屏切换）后立即重排图片：
    /// 适应窗口模式重新 fit 居中；手动缩放 / 平移模式保持画布中心对应的图像点不动，再夹回新画布范围。
    fn relayout_on_canvas_resize(&mut self, old: Vec2, new: Vec2) {
        if (new.x - old.x).abs() < 0.01 && (new.y - old.y).abs() < 0.01 {
            return;
        }
        if self.doc.is_none() {
            return;
        }
        if self.fit_mode {
            self.fit_camera();
            return;
        }
        self.cam.offset[0] += (new.x - old.x) * 0.5;
        self.cam.offset[1] += (new.y - old.y) * 0.5;
        self.clamp_camera_to_canvas();
    }

    fn next(&mut self, delta: isize) {
        if self.files.len() < 2 {
            return;
        }
        let n = self.files.len() as isize;
        let i = (self.index as isize + delta).rem_euclid(n) as usize;
        self.index = i;
        if self.bench.is_some() {
            self.switch_t0 = Some(Instant::now());
        }
        let p = self.files[i].clone();
        self.open_path(p);
    }

    /// 跳到指定下标的同目录图片（越界夹到末张；与当前相同则不动）。
    fn jump_index(&mut self, i: usize) {
        if self.files.is_empty() {
            return;
        }
        let i = i.min(self.files.len() - 1);
        if i == self.index {
            return;
        }
        let p = self.files[i].clone();
        self.open_path(p);
    }

    fn status_text(&self) -> String {
        let edited = if self.ops.is_empty() { "" } else { " · 已编辑" };
        match self.effective_dims() {
            None => "没有打开图片".into(),
            Some((w, h, bytes)) => format!(
                "{}×{} · {} · {:.0}% · {}/{}{}",
                w,
                h,
                human_size(bytes),
                self.cam.zoom * 100.0,
                self.index + 1,
                self.files.len().max(1),
                edited
            ),
        }
    }

    /// 状态行用的尺寸与体积：编辑后显示工作图像的尺寸、预估体积。
    fn effective_dims(&self) -> Option<(u32, u32, u64)> {
        if let Some(w) = &self.work {
            if let Some(d) = &self.doc {
                if self.ops.is_empty() {
                    return Some((d.width, d.height, d.file_bytes));
                }
                return Some((w.w, w.h, d.file_bytes));
            }
        }
        self.doc.as_ref().map(|d| (d.width, d.height, d.file_bytes))
    }

    // ---------------- 第二阶段：编辑（裁切 / 改尺寸 / 另存为 / 撤销） ----------------

    /// 把当前 Doc 物化成「显示方向」的原始像素，作为编辑基线（只做一次）。
    fn ensure_base(&mut self) -> bool {
        if self.base.is_some() {
            return true;
        }
        if self.proxy_pending {
            self.error = Some((
                "大图高清版仍在后台解码，请稍候再编辑".to_string(),
                Instant::now(),
            ));
            return false;
        }
        let Some(doc) = self.doc.clone() else { return false };
        let (w, h) = Doc::display_dims(doc.src_w, doc.src_h, doc.orientation);
        let pixels: Arc<Vec<u8>> = if doc.orientation <= 1 {
            if let Some(arc) = doc.pixels.memory_arc() {
                arc
            } else {
                match doc.pixels.try_to_vec() {
                    Ok(v) => Arc::new(v),
                    Err(e) => {
                        self.error = Some((e, Instant::now()));
                        return false;
                    }
                }
            }
        } else {
            // 与瓦片渲染共用同一张方向映射表，保证编辑基线、裁切坐标与屏幕所见一致
            let len = (w as usize)
                .checked_mul(h as usize)
                .and_then(|n| n.checked_mul(4))
                .unwrap_or(0);
            let mut out = match crate::mapped::alloc_zeroed_bytes(len) {
                Ok(v) => v,
                Err(e) => {
                    self.error = Some((e, Instant::now()));
                    return false;
                }
            };
            let src = doc.pixels.as_slice();
            let stride = (w as usize) * 4;
            for dy in 0..h {
                for dx in 0..w {
                    let (sx, sy) = crate::tiler::orient_src(
                        doc.orientation,
                        dx,
                        dy,
                        doc.src_w,
                        doc.src_h,
                    );
                    let s = (sy as usize * doc.src_w as usize + sx as usize) * 4;
                    let d = dy as usize * stride + dx as usize * 4;
                    out[d..d + 4].copy_from_slice(&src[s..s + 4]);
                }
            }
            Arc::new(out)
        };
        self.base = Some((w, h, pixels.clone()));
        self.work = Some(Work { w, h, pixels });
        true
    }

    /// 用当前工作图像重建渲染用的 Doc（编辑是非破坏的，原文件只读）。
    fn install_work_doc(&mut self) {
        let (Some(work), Some(old)) = (self.work.clone(), self.doc.clone()) else { return };
        let has_alpha = crate::tiler::has_transparency(&work.pixels);
        let doc = Arc::new(Doc {
            path: old.path.clone(),
            src_w: work.w,
            src_h: work.h,
            orientation: 1,
            width: work.w,
            height: work.h,
            pixels: PixelSource::Memory(work.pixels.clone()),
            decode_ms: old.decode_ms,
            file_bytes: old.file_bytes,
            from_plugin: old.from_plugin.clone(),
            has_alpha,
        });
        self.pool().clear();
        self.worker = Some(TileWorker::new(doc.clone()));
        self.doc = Some(doc);
        self.full_quality_at = None;
        self.cam = Camera::fit(work.w, work.h, self.fit_area());
        self.fit_mode = true;
        self.last_level = None;
        self.resize_level = None;
        self.minimap = None;
    }

    fn rebuild_work(&mut self) {
        let Some((bw, bh, base)) = self.base.clone() else { return };
        let ops = self.ops.clone();
        let (work, err) = edit::replay(bw, bh, &base, &ops);
        self.work = Some(work);
        if let Some(e) = err {
            self.error = Some((e, Instant::now()));
        }
        self.install_work_doc();
    }

    fn push_op(&mut self, op: Op) {
        if !self.ensure_base() {
            return;
        }
        self.ops.push(op);
        self.redo.clear();
        self.rebuild_work();
    }

    fn undo_edit(&mut self) {
        if let Some(op) = self.ops.pop() {
            self.redo.push(op);
            if self.ops.is_empty() {
                // 回到原始状态：直接用基线，避免多余重放
                if let Some((w, h, px)) = self.base.clone() {
                    self.work = Some(Work { w, h, pixels: px });
                    self.install_work_doc();
                    self.error = Some(("已回到原始状态（未保存任何修改）".into(), Instant::now()));
                }
            } else {
                self.rebuild_work();
                self.error = Some((format!("已撤销，剩 {} 步", self.ops.len()), Instant::now()));
            }
        }
    }

    fn redo_edit(&mut self) {
        if let Some(op) = self.redo.pop() {
            self.ops.push(op);
            self.rebuild_work();
        }
    }

    /// 进入裁切：默认框为整图内缩 8%。
    fn enter_crop(&mut self) {
        if !self.ensure_base() {
            return;
        }
        let (w, h) = match &self.work {
            Some(k) => (k.w as f32, k.h as f32),
            None => return,
        };
        let inset_x = (w * 0.08).round().max(1.0);
        let inset_y = (h * 0.08).round().max(1.0);
        self.crop.rect = (inset_x, inset_y, (w - inset_x * 2.0).max(8.0), (h - inset_y * 2.0).max(8.0));
        self.crop.ratio = Ratio::Free;
        self.crop.drag = None;
        self.mode = Mode::Crop;
        self.show_thumbs = false;
    }

    fn exit_crop(&mut self) {
        self.mode = Mode::View;
        self.crop.drag = None;
    }

    fn crop_size(&self) -> (u32, u32) {
        let (_, _, w, h) = self.crop.rect;
        (w.round().max(1.0) as u32, h.round().max(1.0) as u32)
    }

    fn img_to_screen(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(
            self.canvas.left() + self.cam.offset[0] + x * self.cam.zoom,
            self.canvas.top() + self.cam.offset[1] + y * self.cam.zoom,
        )
    }

    fn screen_to_img(&self, p: Pos2) -> (f32, f32) {
        (
            (p.x - self.canvas.left() - self.cam.offset[0]) / self.cam.zoom.max(1e-6),
            (p.y - self.canvas.top() - self.cam.offset[1]) / self.cam.zoom.max(1e-6),
        )
    }

    /// 裁切框的 8 个手柄（图像坐标）。
    fn handle_points(&self) -> [(Handle, (f32, f32)); 8] {
        let (x, y, w, h) = self.crop.rect;
        [
            (Handle::Nw, (x, y)),
            (Handle::N, (x + w / 2.0, y)),
            (Handle::Ne, (x + w, y)),
            (Handle::E, (x + w, y + h / 2.0)),
            (Handle::Se, (x + w, y + h)),
            (Handle::S, (x + w / 2.0, y + h)),
            (Handle::Sw, (x, y + h)),
            (Handle::W, (x, y + h / 2.0)),
        ]
    }

    /// 屏幕坐标 p 命中的裁切手柄 / 框内移动（屏幕像素热区：角 13px、边 10px 带宽，小框按比例收窄）。
    fn crop_hit(&self, p: Pos2) -> Option<Handle> {
        let (x, y, w, h) = self.crop.rect;
        let r = Rect::from_min_max(self.img_to_screen(x, y), self.img_to_screen(x + w, y + h));
        let corner_px = 13.0f32;
        for (c, hd) in [
            (r.min, Handle::Nw),
            (r.right_top(), Handle::Ne),
            (r.right_bottom(), Handle::Se),
            (r.left_bottom(), Handle::Sw),
        ] {
            if (p - c).length() <= corner_px {
                return Some(hd);
            }
        }
        let band = (r.width().min(r.height()) * 0.3).clamp(4.0, 10.0);
        let in_x = p.x >= r.left() && p.x <= r.right();
        let in_y = p.y >= r.top() && p.y <= r.bottom();
        if in_x && (p.y - r.top()).abs() <= band {
            return Some(Handle::N);
        }
        if in_x && (p.y - r.bottom()).abs() <= band {
            return Some(Handle::S);
        }
        if in_y && (p.x - r.left()).abs() <= band {
            return Some(Handle::W);
        }
        if in_y && (p.x - r.right()).abs() <= band {
            return Some(Handle::E);
        }
        if r.contains(p) {
            return Some(Handle::Move);
        }
        None
    }

    /// 裁切交互：拖动移动、8 手柄缩放、框外拖出新框、方向键微调。
    fn crop_interact(&mut self, ui: &mut egui::Ui) {
        let Some(work) = self.work.clone() else { return };
        let (iw, ih) = (work.w as f32, work.h as f32);
        let canvas = self.canvas;

        let (ptr, pressed, released, down, shift, ctrl) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.primary_pressed(),
                i.pointer.primary_released(),
                i.pointer.primary_down(),
                i.modifiers.shift,
                i.modifiers.ctrl,
            )
        });
        // 指针在浮动工具条 / 标题栏 / 画廊等其它 UI 之上时，画布不接管按下与拖动。
        // （工具条是本帧之后才创建的 Area，这里读到的是上一帧的 layer 命中结果）
        let over_ui = ui.ctx().is_pointer_over_area();

        // 起手：仅当指针落在画布内、且不在其它 UI 上时才判定
        if pressed && !ctrl {
            if let Some(p) = ptr {
                if canvas.contains(p) && !over_ui {
                    let (ix, iy) = self.screen_to_img(p);
                    let hit = self.crop_hit(p);
                    match hit {
                        Some(hd) => {
                            self.crop.drag = Some(CropDrag {
                                handle: Some(hd),
                                start_ptr: (ix, iy),
                                start_rect: self.crop.rect,
                            });
                        }
                        None => {
                            // 框外按下：以夹到图像内的按下点为锚，拉出新框
                            let ax = if iw > 2.0 * CROP_MIN { ix.clamp(CROP_MIN, iw - CROP_MIN) } else { iw * 0.5 };
                            let ay = if ih > 2.0 * CROP_MIN { iy.clamp(CROP_MIN, ih - CROP_MIN) } else { ih * 0.5 };
                            let start = crop_new_rect((ax, ay), (ax, ay), self.crop.ratio.value(), iw, ih);
                            self.crop.rect = start;
                            self.crop.drag = Some(CropDrag {
                                handle: None,
                                start_ptr: (ix, iy),
                                start_rect: start,
                            });
                        }
                    }
                }
            }
        }
        if down {
            if let (Some(d), Some(p)) = (self.crop.drag, ptr) {
                let (ix, iy) = self.screen_to_img(p);
                let ratio = self.crop.ratio.value();
                self.crop.rect = match d.handle {
                    None => crop_new_rect(
                        (d.start_rect.0, d.start_rect.1),
                        (ix.clamp(0.0, iw), iy.clamp(0.0, ih)),
                        ratio,
                        iw,
                        ih,
                    ),
                    Some(Handle::Move) => {
                        let (sx, sy, sw, sh) = d.start_rect;
                        let nx = sx + (ix - d.start_ptr.0);
                        let ny = sy + (iy - d.start_ptr.1);
                        (
                            nx.clamp(0.0, (iw - sw).max(0.0)),
                            ny.clamp(0.0, (ih - sh).max(0.0)),
                            sw,
                            sh,
                        )
                    }
                    Some(hd) => crop_resize_rect(
                        d.start_rect,
                        hd,
                        ix - d.start_ptr.0,
                        iy - d.start_ptr.1,
                        ratio,
                        iw,
                        ih,
                    ),
                };
            }
        }
        if released {
            self.crop.drag = None;
        }

        // 光标样式：边 / 角缩放、框内移动、框外十字（拖动中保持对应样式）
        if let Some(p) = ptr {
            if canvas.contains(p) && !over_ui {
                let icon = match self.crop.drag.and_then(|d| d.handle) {
                    Some(hd) => crop_handle_cursor(hd),
                    None => match self.crop_hit(p) {
                        Some(hd) => crop_handle_cursor(hd),
                        None => egui::CursorIcon::Crosshair,
                    },
                };
                ui.ctx().set_cursor_icon(icon);
            }
        }

        // 键盘微调：方向键移动 1px（Shift 10px）
        if !ctrl {
            let step = if shift { 10.0 } else { 1.0 };
            let mut d = (0.0f32, 0.0f32);
            ui.input(|i| {
                if i.key_pressed(egui::Key::ArrowLeft) {
                    d.0 -= step;
                }
                if i.key_pressed(egui::Key::ArrowRight) {
                    d.0 += step;
                }
                if i.key_pressed(egui::Key::ArrowUp) {
                    d.1 -= step;
                }
                if i.key_pressed(egui::Key::ArrowDown) {
                    d.1 += step;
                }
            });
            if d.0 != 0.0 || d.1 != 0.0 {
                self.crop.rect.0 = (self.crop.rect.0 + d.0).max(0.0).min(iw - self.crop.rect.2);
                self.crop.rect.1 = (self.crop.rect.1 + d.1).max(0.0).min(ih - self.crop.rect.3);
            }
        }

        // ---- 画：框外遮罩、1px 强调色描边、三分线、8 个方形手柄 ----
        let theme = self.theme;
        let p = ui.painter();
        let (x, y, w, h) = self.crop.rect;
        let r = Rect::from_min_max(self.img_to_screen(x, y), self.img_to_screen(x + w, y + h));
        let scrim = theme.crop_scrim;
        let canvas = self.canvas;
        if r.top() > canvas.top() {
            p.rect_filled(
                Rect::from_min_max(canvas.min, Pos2::new(canvas.right(), r.top())),
                Rounding::ZERO,
                scrim,
            );
        }
        if r.bottom() < canvas.bottom() {
            p.rect_filled(
                Rect::from_min_max(Pos2::new(canvas.left(), r.bottom()), canvas.max),
                Rounding::ZERO,
                scrim,
            );
        }
        if r.left() > canvas.left() {
            p.rect_filled(
                Rect::from_min_max(Pos2::new(canvas.left(), r.top()), Pos2::new(r.left(), r.bottom())),
                Rounding::ZERO,
                scrim,
            );
        }
        if r.right() < canvas.right() {
            p.rect_filled(
                Rect::from_min_max(Pos2::new(r.right(), r.top()), Pos2::new(canvas.right(), r.bottom())),
                Rounding::ZERO,
                scrim,
            );
        }
        p.rect_stroke(r, Rounding::ZERO, Stroke::new(1.0, theme.accent));
        // 三分法参考线
        let thin = Stroke::new(1.0, theme.crop_guide);
        for k in 1..3 {
            let fx = r.left() + r.width() * k as f32 / 3.0;
            let fy = r.top() + r.height() * k as f32 / 3.0;
            p.line_segment([Pos2::new(fx, r.top()), Pos2::new(fx, r.bottom())], thin);
            p.line_segment([Pos2::new(r.left(), fy), Pos2::new(r.right(), fy)], thin);
        }
        // 8 个方形手柄（10px 方块，与 13px / 10px 的命中热区对应）
        for (_, (hx, hy)) in self.handle_points() {
            let c = self.img_to_screen(hx, hy);
            let sq = Rect::from_center_size(c, Vec2::splat(10.0));
            p.rect_filled(sq, Rounding::same(2.0), theme.handle_fill);
            p.rect_stroke(sq, Rounding::same(2.0), Stroke::new(1.4, theme.handle_stroke));
        }
    }

    /// 裁切模式的工具条：比例预设 | 旋转翻转 | 实时宽×高 | 取消 / 保存副本。
    fn crop_toolbar(&mut self, ctx: &egui::Context) {
        let theme = self.theme;
        let mut act: Option<Act> = None;
        let mut set_ratio: Option<Ratio> = None;
        let mut cancel = false;
        let mut save = false;
        let (cw, ch) = self.crop_size();

        let screen = ctx.screen_rect();
        let bar_resp = egui::Area::new(egui::Id::new("crop_bar"))
            .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -12.0))
            .order(egui::Order::Middle)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(theme.overlay())
                    .stroke(Stroke::new(1.0, theme.border))
                    .rounding(Rounding::same(R_SURF))
                    .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                    .shadow(surface_shadow(&theme))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            // 比例预设
                            for r in [Ratio::Free, Ratio::R1x1, Ratio::R4x3, Ratio::R16x9] {
                                let sel = self.crop.ratio == r;
                                let btn = egui::Button::new(
                                    egui::RichText::new(r.label()).size(12.0).color(if sel {
                                        theme.on_accent
                                    } else {
                                        theme.text
                                    }),
                                )
                                .fill(if sel { theme.accent_fill } else { Color32::TRANSPARENT })
                                .stroke(Stroke::new(1.0, if sel { theme.accent_fill } else { theme.border }))
                                .rounding(Rounding::same(R_CTRL))
                                .min_size(Vec2::new(44.0, 28.0));
                                if ui.add(btn).clicked() {
                                    set_ratio = Some(r);
                                }
                            }
                            ui.add_space(4.0);
                            let sep = |ui: &mut egui::Ui| {
                                let (rr, _) = ui.allocate_exact_size(Vec2::new(1.0, 28.0), Sense::hover());
                                ui.painter().rect_filled(rr, Rounding::ZERO, theme.border);
                            };
                            sep(ui);
                            ui.add_space(4.0);
                            // 旋转 / 翻转 / 重置
                            for it in [
                                ToolItem { act: Act::RotL, icon: Icon::RotateCcw, label: "左旋", hint: "逆时针 90°", enabled: true },
                                ToolItem { act: Act::RotR, icon: Icon::Rotate, label: "右旋", hint: "顺时针 90°", enabled: true },
                                ToolItem { act: Act::FlipH, icon: Icon::Flip, label: "水平翻转", hint: "水平翻转", enabled: true },
                                ToolItem { act: Act::FlipV, icon: Icon::FlipV, label: "垂直翻转", hint: "垂直翻转", enabled: true },
                                ToolItem { act: Act::Reset, icon: Icon::Reset, label: "重置", hint: "回到打开时的状态", enabled: !self.ops.is_empty() },
                            ] {
                                if tool_button(ui, &it, &theme, true).clicked() && it.enabled {
                                    act = Some(it.act);
                                }
                            }
                            ui.add_space(4.0);
                            sep(ui);
                            ui.add_space(6.0);
                            // 实时裁剪宽×高
                            ui.label(
                                egui::RichText::new(format!("{cw} × {ch}"))
                                    .size(12.0)
                                    .color(theme.text)
                                    .monospace(),
                            );
                            ui.add_space(6.0);
                            sep(ui);
                            ui.add_space(6.0);
                            if btn_secondary(ui, "取消", &theme).clicked() {
                                cancel = true;
                            }
                            if btn_primary(ui, "保存副本", &theme).clicked() {
                                save = true;
                            }
                        });
                    });
            });

        // 状态行（贴在裁切工具条正上方，位置同样只跟窗口走）
        let crop_bar_rect = bar_resp.response.rect;
        let crop_status_dy = crop_bar_rect.top() - 4.0 - screen.bottom();
        egui::Area::new(egui::Id::new("status_line"))
            .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, crop_status_dy))
            .order(egui::Order::Middle)
            .interactable(false)
            .show(ctx, |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(format!(
                            "裁切 · {}×{} · 方向键微调（Shift ×10）· Esc 取消",
                            cw, ch
                        ))
                        .size(11.0)
                        .color(theme.scrim_text),
                    )
                    .extend(),
                );
            });

        if let Some(r) = set_ratio {
            self.crop.ratio = r;
            if let Some(ratio) = r.value() {
                let (_, _, w, h) = self.crop.rect;
                // 以框中心为锚，按目标比例重算高度
                let cx = self.crop.rect.0 + w / 2.0;
                let cy = self.crop.rect.1 + h / 2.0;
                let (iw, ih) = match &self.work {
                    Some(k) => (k.w as f32, k.h as f32),
                    None => (w, h),
                };
                let mut nw = w;
                let mut nh = w / ratio;
                if nh > ih {
                    nh = ih;
                    nw = ih * ratio;
                }
                if nw > iw {
                    nw = iw;
                    nh = iw / ratio;
                }
                self.crop.rect = (
                    (cx - nw / 2.0).clamp(0.0, (iw - nw).max(0.0)),
                    (cy - nh / 2.0).clamp(0.0, (ih - nh).max(0.0)),
                    nw,
                    nh,
                );
            }
        }
        if let Some(a) = act {
            match a {
                Act::RotL => {
                    self.rotate_crop(false);
                }
                Act::RotR => {
                    self.rotate_crop(true);
                }
                Act::FlipH => {
                    self.flip_crop(true);
                }
                Act::FlipV => {
                    self.flip_crop(false);
                }
                Act::Reset => {
                    self.ops.clear();
                    self.redo.clear();
                    self.base = None;
                    self.work = None;
                    self.mode = Mode::View;
                    if let Some(doc) = self.doc.clone() {
                        let p = doc.path.clone();
                        self.open_path(p);
                    }
                }
                _ => {}
            }
        }
        if cancel {
            self.exit_crop();
        }
        if save {
            self.commit_crop_and_save();
        }
    }

    /// 旋转（裁切模式下）：图像与裁切框同步旋转。
    fn rotate_crop(&mut self, cw: bool) {
        let (x, y, w, h) = self.crop.rect;
        let (iw, ih) = match &self.work {
            Some(k) => (k.w as f32, k.h as f32),
            None => return,
        };
        self.push_op(if cw { Op::RotateCw } else { Op::RotateCcw });
        let (nx, ny, nw, nh) = if cw {
            (ih - y - h, x, h, w)
        } else {
            (y, iw - x - w, h, w)
        };
        self.crop.rect = (nx.max(0.0), ny.max(0.0), nw, nh);
    }

    fn flip_crop(&mut self, horizontal: bool) {
        let (x, y, w, h) = self.crop.rect;
        let (iw, ih) = match &self.work {
            Some(k) => (k.w as f32, k.h as f32),
            None => return,
        };
        self.push_op(if horizontal { Op::FlipH } else { Op::FlipV });
        if horizontal {
            self.crop.rect.0 = (iw - x - w).max(0.0);
        } else {
            self.crop.rect.1 = (ih - y - h).max(0.0);
        }
    }

    /// 「保存副本」：先把裁切写进 op 栈，再打开另存为对话框。
    /// 取整后再按当前图像尺寸兜底夹紧一次，保证写入的选区一定落在图内且宽高 ≥ 1。
    fn commit_crop_and_save(&mut self) {
        let (iw, ih) = match &self.work {
            Some(k) => (k.w, k.h),
            None => return,
        };
        let (x, y, w, h) = self.crop.rect;
        let x0 = (x.round() as i64).clamp(0, iw.saturating_sub(1) as i64) as u32;
        let y0 = (y.round() as i64).clamp(0, ih.saturating_sub(1) as i64) as u32;
        let w0 = (w.round() as i64).clamp(1, (iw - x0) as i64) as u32;
        let h0 = (h.round() as i64).clamp(1, (ih - y0) as i64) as u32;
        self.push_op(Op::Crop { x: x0, y: y0, w: w0, h: h0 });
        self.mode = Mode::View;
        self.open_saveas();
    }

    // ---- 改尺寸 ----

    fn open_resize(&mut self) {
        if !self.ensure_base() {
            return;
        }
        let (w, h) = match &self.work {
            Some(k) => (k.w, k.h),
            None => return,
        };
        self.resize_dlg = Some(ResizeDlg { w, h, lock: true, percent: 100.0, filter: Filter::Lanczos3 });
        self.mode = Mode::View;
    }

    fn resize_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.resize_dlg.take() else { return };
        let theme = self.theme;
        let (ow, oh) = match &self.work {
            Some(k) => (k.w, k.h),
            None => {
                self.resize_dlg = None;
                return;
            }
        };
        let mut close = false;
        let mut go_save = false;
        let screen = ctx.screen_rect();

        // 遮罩放在 Order::Middle（低于弹窗的 Foreground）：egui 在遮罩被按下时会把它抬到同层最顶，
        // 若与弹窗同为 Foreground，遮罩会被抬到弹窗之上，把弹窗压暗并拦截所有点击（灰态卡死）。
        // 点击遮罩只拦截输入，不关闭弹窗；只能由弹窗自身的关闭 / 取消 / 完成按钮关闭。
        egui::Area::new(egui::Id::new("resize_scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                ui.allocate_response(screen.size(), Sense::click_and_drag());
                ui.painter().rect_filled(screen, Rounding::ZERO, theme.scrim);
            });

        egui::Area::new(egui::Id::new("resize_card"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(theme.overlay())
                    .stroke(Stroke::new(1.0, theme.border))
                    .rounding(Rounding::same(R_SURF))
                    .inner_margin(egui::Margin::symmetric(18.0, 14.0))
                    .shadow(surface_shadow(&theme))
                    .show(ui, |ui| {
                        ui.set_width(420.0);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("修改尺寸").size(14.0).strong().color(theme.text));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if dialog_close_btn(ui, &theme) {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(10.0);

                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("宽度").size(12.0).color(theme.text_dim));
                            let changed_w = ui
                                .add(egui::DragValue::new(&mut dlg.w).speed(1.0).range(1..=200_000))
                                .changed();
                            ui.label(egui::RichText::new("高度").size(12.0).color(theme.text_dim));
                            let changed_h = ui
                                .add(egui::DragValue::new(&mut dlg.h).speed(1.0).range(1..=200_000))
                                .changed();
                            ui.label(egui::RichText::new("像素").size(11.0).color(theme.text_dim));
                            if changed_w && dlg.lock {
                                dlg.h = ((dlg.w as f32) * oh as f32 / ow as f32).round().max(1.0) as u32;
                            } else if changed_h && dlg.lock {
                                dlg.w = ((dlg.h as f32) * ow as f32 / oh as f32).round().max(1.0) as u32;
                            }
                        if changed_w || changed_h {
                                dlg.percent = (dlg.w as f32 / ow.max(1) as f32 * 100.0).clamp(5.0, 400.0);
                            }
                        });
                        ui.add_space(4.0);
                        if check_square(
                            ui,
                            if dlg.lock { Tri::On } else { Tri::Off },
                            "锁定宽高比",
                            &theme,
                        )
                        .clicked()
                        {
                            dlg.lock = !dlg.lock;
                            if dlg.lock {
                                dlg.h = ((dlg.w as f32) * oh as f32 / ow as f32).round().max(1.0) as u32;
                            }
                        }
                        let mut pct = dlg.percent;
                        if set_slider_row(ui, &theme, "按百分比", &mut pct, 5.0, 400.0, 1.0, " %") {
                            dlg.percent = pct;
                            dlg.w = ((ow as f32) * pct / 100.0).round().max(1.0) as u32;
                            dlg.h = ((oh as f32) * pct / 100.0).round().max(1.0) as u32;
                        }
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("重采样").size(12.0).color(theme.text_dim));
                            egui::ComboBox::from_id_salt("resize_filter")
                                .selected_text(dlg.filter.label())
                                .width(220.0)
                                .show_ui(ui, |ui| {
                                    for f in [Filter::Lanczos3, Filter::CatmullRom, Filter::Nearest] {
                                        ui.selectable_value(&mut dlg.filter, f, f.label());
                                    }
                                });
                        });
                        ui.add_space(8.0);
                        let sep = Rect::from_min_size(ui.available_rect_before_wrap().min, Vec2::new(420.0, 1.0));
                        ui.painter().rect_filled(sep, Rounding::ZERO, theme.border);
                        ui.add_space(8.0);

                        let jpg = edit::estimate_bytes(dlg.w, dlg.h, "jpg", 90);
                        let png = edit::estimate_bytes(dlg.w, dlg.h, "png", 100);
                        ui.label(
                            egui::RichText::new(format!(
                                "{}×{} → {}×{}　预估输出：JPEG q90 约 {} / PNG 约 {}",
                                ow, oh, dlg.w, dlg.h, human_size(jpg), human_size(png)
                            ))
                            .size(11.0)
                            .color(theme.text_dim),
                        );
                        ui.add_space(10.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), CTRL_H),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if btn_primary(ui, "另存为…", &theme).clicked() {
                                    go_save = true;
                                }
                                ui.add_space(4.0);
                                if btn_secondary(ui, "取消", &theme).clicked() {
                                    close = true;
                                }
                            },
                        );
                    });
            });

        if go_save {
            self.push_op(Op::Resize { w: dlg.w, h: dlg.h, filter: dlg.filter });
            self.open_saveas();
            return;
        }
        // 弹窗只由自身的关闭 / 取消 / 完成按钮关闭，点遮罩或按 Esc 都不关闭
        if close {
            self.resize_dlg = None;
        } else {
            self.resize_dlg = Some(dlg);
        }
    }

    // ---- 另存为 ----
}

/// 另存为默认输出格式：优先跟随原图格式，别名归一（jpeg/jfif→jpg、tiff→tif），
/// 原格式不在可写格式内（HEIC/RAW/SVG 等）时回退 PNG。返回 `encode::WRITE_EXTS` 的下标。
fn default_save_fmt(ext: &str) -> usize {
    let lower = ext.to_ascii_lowercase();
    let norm = match lower.as_str() {
        "jpeg" | "jfif" | "jpe" => "jpg",
        "tiff" => "tif",
        other => other,
    };
    encode::WRITE_EXTS
        .iter()
        .position(|e| *e == norm)
        .or_else(|| encode::WRITE_EXTS.iter().position(|e| *e == "png"))
        .unwrap_or(0)
}

impl App {
    fn open_saveas(&mut self) {
        let Some(doc) = self.doc.clone() else { return };
        let dir = doc
            .path
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| ".".into());
        let stem = doc
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "image".into());
        // 输出格式默认跟随原图格式（PNG→PNG、JPG→JPG、WebP→WebP、BMP/TIF/GIF/ICO 同理）；
        // 原格式不在可写格式内（HEIC/RAW/SVG 等）时回退到 PNG。下拉里仍可手动改。
        let fmt = default_save_fmt(doc.path.extension().and_then(|e| e.to_str()).unwrap_or(""));
        let ext = encode::WRITE_EXTS[fmt];
        let mut n = 1;
        let mut name = format!("{stem}_copy.{ext}");
        while std::path::Path::new(&dir).join(&name).exists() {
            n += 1;
            name = format!("{stem}_copy_{n}.{ext}");
        }
        self.save_dlg = Some(SaveDlg {
            fmt,
            quality: 90,
            keep_exif: true,
            keep_icc: true,
            dir,
            name,
        });
    }

    fn saveas_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.save_dlg.take() else { return };
        let theme = self.theme;
        let mut close = false;
        let mut do_save = false;
        let screen = ctx.screen_rect();

        // 遮罩在 Middle 层，弹窗在 Foreground 层；点遮罩只拦截输入，不关闭弹窗
        egui::Area::new(egui::Id::new("save_scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                ui.allocate_response(screen.size(), Sense::click_and_drag());
                ui.painter().rect_filled(screen, Rounding::ZERO, theme.scrim);
            });

        egui::Area::new(egui::Id::new("save_card"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(theme.overlay())
                    .stroke(Stroke::new(1.0, theme.border))
                    .rounding(Rounding::same(R_SURF))
                    .inner_margin(egui::Margin::symmetric(18.0, 14.0))
                    .shadow(surface_shadow(&theme))
                    .show(ui, |ui| {
                        ui.set_width(460.0);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("另存为").size(14.0).strong().color(theme.text));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if dialog_close_btn(ui, &theme) {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new("只写新文件，永不覆盖原图；动图只导出首帧。")
                                .size(10.5)
                                .color(theme.text_dim),
                        );
                        ui.add_space(10.0);

                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("格式").size(12.0).color(theme.text_dim));
                            let sel = encode::WRITE_EXTS[dlg.fmt].to_uppercase();
                            egui::ComboBox::from_id_salt("save_fmt")
                                .selected_text(sel)
                                .width(90.0)
                                .show_ui(ui, |ui| {
                                    for (i, e) in encode::WRITE_EXTS.iter().enumerate() {
                                        if ui
                                            .selectable_value(&mut dlg.fmt, i, e.to_uppercase())
                                            .clicked()
                                        {
                                            // 换格式时同步改扩展名
                                            let stem = std::path::Path::new(&dlg.name)
                                                .file_stem()
                                                .map(|s| s.to_string_lossy().into_owned())
                                                .unwrap_or_else(|| "image".into());
                                            dlg.name = format!("{stem}.{e}");
                                        }
                                    }
                                });
                            });
                        let ext_now = encode::WRITE_EXTS[dlg.fmt];
                        // 有损格式（JPEG / TIFF-JPEG / 有损 WebP）才给质量滑块
                        if matches!(ext_now, "jpg" | "tif" | "webp") {
                            ui.add_space(8.0);
                            let mut q = dlg.quality as f32;
                            if set_slider_row(ui, &theme, "质量", &mut q, 30.0, 100.0, 1.0, "") {
                                dlg.quality = q.round().clamp(30.0, 100.0) as u8;
                            }
                            if ext_now == "webp" {
                                ui.add_space(2.0);
                                ui.label(
                                    egui::RichText::new("WebP：100 为无损压缩，其余为有损压缩")
                                        .size(10.5)
                                        .color(theme.text_dim),
                                );
                            }
                        } else {
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new("该格式为无损或索引色存储，无需设置质量")
                                    .size(10.5)
                                    .color(theme.text_dim),
                            );
                        }
                        if ext_now == "jpg" {
                            ui.add_space(4.0);
                            if check_square(
                                ui,
                                if dlg.keep_exif { Tri::On } else { Tri::Off },
                                "保留 EXIF（Orientation 强制写 1）",
                                &theme,
                            )
                            .clicked()
                            {
                                dlg.keep_exif = !dlg.keep_exif;
                            }
                            if check_square(
                                ui,
                                if dlg.keep_icc { Tri::On } else { Tri::Off },
                                "保留 ICC 色彩配置",
                                &theme,
                            )
                            .clicked()
                            {
                                dlg.keep_icc = !dlg.keep_icc;
                            }
                        }
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("目录").size(12.0).color(theme.text_dim));
                            ui.add(
                                egui::TextEdit::singleline(&mut dlg.dir)
                                    .desired_width(380.0)
                                    .hint_text("保存到哪个文件夹"),
                            );
                        });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("文件名").size(12.0).color(theme.text_dim));
                            ui.add(
                                egui::TextEdit::singleline(&mut dlg.name)
                                    .desired_width(380.0)
                                    .hint_text("文件名（含扩展名）"),
                            );
                        });
                        ui.add_space(8.0);
                        let (ew, eh) = match &self.work {
                            Some(k) => (k.w, k.h),
                            None => (0, 0),
                        };
                        let ext = encode::WRITE_EXTS[dlg.fmt];
                        let est = edit::estimate_bytes(ew, eh, ext, dlg.quality);
                        ui.label(
                            egui::RichText::new(format!(
                                "{}×{} · 预估 {} · 实际体积以写盘结果为准",
                                ew,
                                eh,
                                human_size(est)
                            ))
                            .size(10.5)
                            .color(theme.text_dim),
                        );
                        ui.add_space(10.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), CTRL_H),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if btn_primary(ui, "保存", &theme).clicked() {
                                    do_save = true;
                                }
                                ui.add_space(4.0);
                                if btn_secondary(ui, "取消", &theme).clicked() {
                                    close = true;
                                }
                            },
                        );
                    });
            });

        if do_save {
            self.save_dlg = Some(dlg);
            self.do_save();
            return;
        }
        // 弹窗只由自身的关闭 / 取消 / 保存按钮关闭，点遮罩或按 Esc 都不关闭
        if close {
            self.save_dlg = None;
        } else {
            self.save_dlg = Some(dlg);
        }
    }

    fn do_save(&mut self) {
        let Some(dlg) = self.save_dlg.take() else { return };
        let Some(work) = self.work.clone() else { return };
        let Some(doc) = self.doc.clone() else { return };
        let mut path = std::path::Path::new(&dlg.dir).join(&dlg.name);
        // 文件名与扩展名不一致时以所选格式为准
        let ext = encode::WRITE_EXTS[dlg.fmt];
        let want_ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if want_ext != ext && !(ext == "jpg" && want_ext == "jpeg") {
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "image".into());
            path = path.with_file_name(format!("{stem}.{ext}"));
        }
        // 已存在就自动加序号，避免误覆盖别人的文件
        if path.exists() {
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "image".into());
            let dir = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
            let mut n = 2;
            loop {
                let cand = dir.join(format!("{stem}_{n}.{ext}"));
                if !cand.exists() {
                    path = cand;
                    break;
                }
                n += 1;
            }
        }
        let t0 = Instant::now();
        let opts = SaveOpts {
            quality: dlg.quality,
            keep_exif: dlg.keep_exif,
            keep_icc: dlg.keep_icc,
            allow_overwrite: false,
            src: Some(doc.path.as_path()),
        };
        match encode::write_image(&path, work.w, work.h, &work.pixels, &opts) {
            Ok(()) => {
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                self.error = Some((
                    format!(
                        "已保存副本（{}，{:.0} ms）：{}",
                        human_size(bytes),
                        ms,
                        path.display()
                    ),
                    Instant::now(),
                ));
                crate::log_line(&format!("saved {} {}x{} in {ms:.1}ms", path.display(), work.w, work.h));
            }
            Err(e) => self.error = Some((format!("保存失败：{e}"), Instant::now())),
        }
    }

    // ---------------- 标题栏 ----------------
    fn title_bar(&mut self, ctx: &egui::Context) {
        // 真全屏：无标题栏，整个窗口只显示图片内容（退出全屏由 Esc 触发）
        if self.fullscreen {
            return;
        }
        let theme = self.theme;
        let icon_tex = self.pick_icon_tex(16.0, ctx.pixels_per_point()).cloned();
        let mut toggle_max = false;
        let mut toggle_fs = false;
        let mut open_settings = false;
        egui::TopBottomPanel::top("titlebar")
            .exact_height(TITLE_H)
            .frame(egui::Frame::none().fill(theme.titlebar_fill()).inner_margin(egui::Margin::symmetric(8.0, 0.0)))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    match &icon_tex {
                        Some(t) => {
                            ui.painter().image(
                                t.id(),
                                ir,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        None => paint_app_icon(ui.painter(), ir, &theme),
                    }
                    ui.add_space(6.0);
                    let name = self
                        .doc
                        .as_ref()
                        .map(|d| {
                            d.path
                                .file_name()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_default()
                        })
                        .unwrap_or_else(|| "简单图片查看器".into());
                    // 编辑/裁切时文件名前面加模式名
                    let shown = match self.mode {
                        Mode::Crop => format!("裁切 · {name}"),
                        Mode::View => {
                            if self.ops.is_empty() {
                                name
                            } else {
                                format!("编辑 · {name}")
                            }
                        }
                    };
                    ui.label(egui::RichText::new(shown).size(12.5).color(theme.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if win_btn(ui, WinGlyph::Close, &theme, true).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if win_btn(ui, WinGlyph::Max, &theme, false).clicked() {
                            toggle_max = true;
                        }
                        if win_btn(ui, WinGlyph::Min, &theme, false).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                        // 全屏（窗口按钮组内，图标随状态切换）与设置齿轮（在窗口按钮左边）
                        let fs_tip = if self.fullscreen { "退出全屏" } else { "全屏" };
                        if title_icon_btn(ui, TitleIcon::Fullscreen, &theme, self.fullscreen, fs_tip)
                            .clicked()
                        {
                            toggle_fs = true;
                        }
                        if title_icon_btn(ui, TitleIcon::Gear, &theme, self.show_settings, "设置")
                            .clicked()
                        {
                            open_settings = true;
                        }
                        // 标题栏拖动 / 双击最大化由系统原生处理（WM_NCHITTEST → HTCAPTION，见 wndhook.rs）。
                        // 这里只需占住剩余空间并记录拖动区右边界（按钮组左缘），供原生命中测试排除按钮区域。
                        let drag = ui.allocate_response(
                            ui.available_size_before_wrap(),
                            Sense::hover(),
                        );
                        self.title_drag_right = drag.rect.right();
                    });
                });
                let r = ui.min_rect();
                let sep = Rect::from_min_size(
                    Pos2::new(r.left(), r.bottom() - 1.0),
                    Vec2::new(r.width(), 1.0),
                );
                ui.painter().rect_filled(sep, Rounding::ZERO, theme.border);
            });
        if toggle_max {
            // 以系统当前最大化状态为准（标题栏原生双击最大化/还原后本地 bool 不会同步）
            let want = !crate::wndhook::is_zoomed();
            self.maximized = want;
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(want));
        }
        if toggle_fs {
            self.set_fullscreen(ctx, !self.fullscreen);
        }
        if open_settings {
            if self.show_settings {
                self.show_settings = false;
            } else {
                self.show_settings = true;
                self.close_transient_popups();
            }
        }
    }

    /// 进入 / 退出真全屏：系统无边框全屏覆盖整个显示器（含任务栏），窗口位置与尺寸由系统记忆并在退出时恢复。
    fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        if self.fullscreen == on {
            return;
        }
        self.fullscreen = on;
        let pref = self.theme_pref();
        if self.glass_on {
            // 全屏时关闭系统玻璃并使用不透明主题；退出全屏后恢复。
            let _ = crate::glass::apply(
                crate::wndhook::hwnd(),
                !on,
                pref.resolve() == ThemeMode::Light,
            );
            self.theme = Theme::of_glass(pref, self.glass_theme_on());
            self.theme.apply(ctx);
        }
        if on {
            self.close_transient_popups();
            self.error = Some(("已进入全屏 · 按 Esc 退出".into(), Instant::now()));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
        ctx.request_repaint();
    }

    /// 当前是否允许按 Esc 退出全屏：看图模式且没有弹窗 / 菜单 / 画廊 / 引导在占用 Esc。
    fn fullscreen_esc_allowed(&self) -> bool {
        self.fullscreen
            && self.mode == Mode::View
            && !self.typing()
            && !self.show_thumbs
            && self.wizard.is_none()
            && self.ctx_menu.is_none()
    }

    /// 打开设置弹窗时收起其它临时层（右键菜单 / 画廊）。
    fn close_transient_popups(&mut self) {
        self.ctx_menu = None;
        self.show_thumbs = false;
    }

    // ---------------- 画布 ----------------
    fn canvas_ui(&mut self, ctx: &egui::Context) {
        let theme = self.theme;
        let pool_arc = self.pool.clone();
        egui::CentralPanel::default()
            // 玻璃模式下底框保持透明，画布底色只在下方统一画一遍，避免半透明叠两层。
            .frame(egui::Frame::none().fill(if theme.glass { Color32::TRANSPARENT } else { theme.canvas }))
            .show(ctx, |ui| {
                let prev_canvas_size = self.canvas.size();
                let rect = ui.available_rect_before_wrap();
                self.canvas = rect;
                // 画布尺寸变化（窗口缩放 / 最大化还原 / 全屏切换）：当帧立即重排图片
                self.relayout_on_canvas_resize(prev_canvas_size, rect.size());
                let resp = ui.allocate_rect(rect, Sense::click_and_drag());

                // 超窗时右下角的小地图（鸟瞰图）：先算好矩形，命中它时画布不做平移 / 缩放 / 点击
                let doc_for_mm = self.doc.clone();
                let mm = match &doc_for_mm {
                    Some(d) if self.minimap_visible(rect, d) => {
                        Some(minimap_layout(rect, d.width, d.height))
                    }
                    _ => None,
                };
                let over_mm = match (ui.input(|i| i.pointer.interact_pos()), mm) {
                    (Some(p), Some((box_rect, _))) => box_rect.contains(p),
                    _ => false,
                };

                // 左右浮动切图按钮盖在画布之上的小圆区域时，滚轮仍照常缩放图片
                let over_nav = ui
                    .input(|i| i.pointer.hover_pos())
                    .map(|p| {
                        rect.contains(p)
                            && matches!(
                                ctx.layer_id_at(p),
                                Some(l)
                                    if l == egui::LayerId::new(
                                        egui::Order::Middle,
                                        egui::Id::new("edge_nav_left")
                                    ) || l == egui::LayerId::new(
                                        egui::Order::Middle,
                                        egui::Id::new("edge_nav_right")
                                    )
                            )
                    })
                    .unwrap_or(false);
                if (resp.hovered() || over_nav) && !over_mm {
                    let (scroll, pos) =
                        ui.input(|i| (i.smooth_scroll_delta.y, i.pointer.hover_pos()));
                    if scroll.abs() > 0.1 {
                        let anchor = pos.unwrap_or(rect.center());
                        self.zoom_at(anchor, (scroll * 0.0015).exp());
                    }
                }
                // 裁切模式下画布不做平移（拖动留给裁切框），其余模式照常
                if self.mode == Mode::View
                    && !over_mm
                    && resp.dragged_by(egui::PointerButton::Primary)
                {
                    let d = resp.drag_delta();
                    if d != Vec2::ZERO {
                        self.cam.offset[0] += d.x;
                        self.cam.offset[1] += d.y;
                        self.fit_mode = false;
                    }
                }
                // 右键：弹出画面右键菜单（仅看图模式、没有弹窗 / 浮层 / 引导时）
                if resp.secondary_clicked() && self.ctx_menu_allowed() {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        self.ctx_menu = Some(CtxMenu { pos });
                    }
                }
                // 单击 / 双击判定：不依赖 egui 的 double_clicked()（它按全局连击计数，
                // 慢速连点、或先点按钮再点画布都会被判成双击），改为自建
                // 「同一位置 ±6px 且间隔 <0.35s」判定，单击绝不触发缩放模式切换。
                if resp.clicked() && !over_mm {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        // 缩略图画廊打开时，点画布空白处 = 收起画廊（本次点击不参与双击判定）
                        if self.show_thumbs {
                            self.show_thumbs = false;
                            self.last_click = None;
                        } else {
                            let now = Instant::now();
                            let is_dbl = match self.last_click {
                                Some((t0, p0)) => {
                                    t0.elapsed().as_secs_f32() < 0.35 && (pos - p0).length() <= 6.0
                                }
                                None => false,
                            };
                            self.last_click = if is_dbl { None } else { Some((now, pos)) };
                            if is_dbl
                                && self.mode == Mode::View
                                && !self.show_settings
                                && self.wizard.is_none()
                                && self.ctx_menu.is_none()
                            {
                                // 常见看图习惯：画布内双击图片切换全屏（再次双击退出）；
                                // 适应窗口仍由工具条「适应窗口」与数字键 0 负责。
                                self.set_fullscreen(ctx, !self.fullscreen);
                            }
                        }
                    }
                }
                // 撤销 / 重做（Ctrl+Z / Ctrl+Shift+Z）、Esc 退出裁切
                if !self.typing() && !self.show_thumbs {
                    let (z, ctrl, shift, esc) = ui.input(|i| {
                        (
                            i.key_pressed(egui::Key::Z),
                            i.modifiers.ctrl,
                            i.modifiers.shift,
                            i.key_pressed(egui::Key::Escape),
                        )
                    });
                    if z && ctrl {
                        if shift {
                            self.redo_edit();
                        } else {
                            self.undo_edit();
                        }
                    }
                    if esc && self.mode == Mode::Crop {
                        self.exit_crop();
                    }
                }
                if self.arrow_nav_allowed() {
                    if ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                        self.next(1);
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                        self.next(-1);
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Num0)) {
                        self.fit_camera();
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Num1)) {
                        self.zoom_to(1.0);
                    }
                    // PageUp / PageDown 同样上/下一张（循环），Home / End 跳到首张 / 末张
                    if ui.input(|i| i.key_pressed(egui::Key::PageUp)) {
                        self.next(-1);
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::PageDown)) {
                        self.next(1);
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Home)) {
                        self.jump_index(0);
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::End)) {
                        self.jump_index(usize::MAX);
                    }
                    // Ctrl+C 复制当前显示图到剪贴板；Delete 删除当前图（先弹二次确认）
                    if ui.input(|i| i.modifiers.ctrl && !i.modifiers.shift && i.key_pressed(egui::Key::C))
                    {
                        self.copy_image_to_clipboard();
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Delete)) {
                        if let Some(d) = &self.doc {
                            self.confirm_delete = Some(d.path.clone());
                        }
                    }
                }
                // Ctrl+O：弹系统文件选择框打开图片（与空态「打开图片」按钮同一入口）
                if !self.typing()
                    && !self.show_thumbs
                    && !self.show_settings
                    && self.mode == Mode::View
                    && ui.input(|i| i.modifiers.ctrl && !i.modifiers.shift && i.key_pressed(egui::Key::O))
                {
                    if let Some(p) = crate::system::pick_image_file(ctx) {
                        self.open_path(p);
                    }
                }

                ui.painter().rect_filled(rect, Rounding::ZERO, theme.canvas_fill());
                self.pump_tiles(ctx);

                if let Some(doc) = self.doc.clone() {
                    let ppp = ctx.pixels_per_point();
                    // 图像显示矩形（窗口坐标，点）：图像左上角在画布中的位置 + 显示尺寸
                    let disp = Rect::from_min_size(
                        Pos2::new(
                            rect.left() + self.cam.offset[0],
                            rect.top() + self.cam.offset[1],
                        ),
                        Vec2::new(
                            doc.width as f32 * self.cam.zoom,
                            doc.height as f32 * self.cam.zoom,
                        ),
                    );
                    // 透明图：先在图像显示区域内铺棋盘格（在图像之下，透明像素透出来）
                    if doc.has_alpha {
                        paint_checker(
                            ui.painter(),
                            rect,
                            disp,
                            ppp,
                            theme.checker_a,
                            theme.checker_b,
                        );
                    }
                    let mut need: Vec<TileKey> = Vec::new();
                    let mut ready = false;
                    let mut verts = Vec::new();
                    let mut draws = Vec::new();
                    let resizing = self.resizing();
                    // 缩放期间锁定变化前的瓦片级别；缩放停止后，目标级别头像补齐前继续用旧级别顶着画，
                    // 避免拖动窗口 / 最大化还原 / 全屏切换过程中出现整片空白或闪烁。
                    let hold = if resizing {
                        self.resize_level.or(self.last_level)
                    } else {
                        self.last_level
                    };
                    {
                        let mut pool = pool_arc.lock().unwrap_or_else(|e| e.into_inner());
                        let fb = render::build_frame(
                            &doc,
                            &self.cam,
                            [rect.width(), rect.height()],
                            ppp,
                            &mut pool,
                            self.frame_no,
                            hold,
                        );
                        if resizing && self.resize_level.is_none() && self.last_level.is_some() {
                            self.resize_level = hold;
                        }
                        if !resizing {
                            self.resize_level = None;
                        }
                        self.last_level = Some(fb.level);
                        need = fb.wanted;
                        ready = fb.level == fb.target_level
                            && fb.tiles_needed > 0
                            && need.iter().all(|k| pool.contains(k));
                        verts = fb.verts;
                        draws = fb.draws;
                    }
                    if !draws.is_empty() {
                        let cb = TilesCallback {
                            verts,
                            draws,
                            size_px: [rect.width() * ppp, rect.height() * ppp],
                            pool: pool_arc.clone(),
                        };
                        ui.painter().add(egui::Shape::Callback(
                            egui_wgpu::Callback::new_paint_callback(rect, cb).into(),
                        ));
                    }
                    // 图片边界：柔和多层投影 + 1 物理像素细边线（在图像之上）
                    paint_image_border(ui.painter(), rect, disp, ppp, &theme);
                    if self.full_quality_at.is_none() && ready {
                        self.full_quality_at = Some(Instant::now());
                    }
                    // 缩放中暂停请求新瓦片（等尺寸稳定后一次补齐），避免边拖边缩时瓦片生成/上传风暴
                    if !resizing {
                        if let Some(w) = &mut self.worker {
                            let pool = pool_arc.lock().unwrap_or_else(|e| e.into_inner());
                            for k in &need {
                                if !pool.contains(k) {
                                    w.request(*k);
                                }
                            }
                        }
                    }
                    if self.worker.as_ref().map(|w| w.inflight_count() > 0).unwrap_or(false)
                        && !resizing
                    {
                        ctx.request_repaint();
                    }
                    // 超窗小地图（鸟瞰）：整图缩略 + 当前视口矩形，可拖动定位
                    if let Some((box_rect, img_rect)) = mm {
                        self.minimap_ui(ui, ctx, rect, &doc, box_rect, img_rect);
                    }
                    if self.mode == Mode::Crop {
                        self.crop_interact(ui);
                    }
                } else if self.load_rx.is_some() {
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        if self.loading_big { "正在解码大图…" } else { "正在打开…" },
                        FontId::proportional(14.0),
                        theme.text_dim,
                    );
                } else {
                    // 空态：居中「打开图片」主按钮（点击弹系统文件选择框）+ 功能提示
                    let bw = 136.0;
                    let bh = 40.0;
                    let btn_rect = Rect::from_center_size(
                        rect.center() + Vec2::new(0.0, -12.0),
                        Vec2::new(bw, bh),
                    );
                    if let Some((box_rect, _)) = mm {
                        let _ = box_rect;
                    }
                    let br = ui.interact(btn_rect, ui.id().with("empty_open_btn"), Sense::click());
                    if br.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let fill = if br.is_pointer_button_down_on() {
                        mix_color(theme.accent_fill, Color32::BLACK, 0.10)
                    } else if br.hovered() {
                        mix_color(theme.accent_fill, Color32::WHITE, 0.12)
                    } else {
                        theme.accent_fill
                    };
                    ui.painter().rect_filled(btn_rect, Rounding::same(9.0), fill);
                    // 图标（相框）+ 文字
                    let ts = ui.fonts(|f| {
                        f.layout_no_wrap(
                            "打开图片".to_owned(),
                            FontId::proportional(14.0),
                            theme.on_accent,
                        )
                    });
                    let content_w = 16.0 + 7.0 + ts.size().x;
                    let start_x = btn_rect.center().x - content_w * 0.5;
                    paint_icon_open(
                        ui.painter(),
                        Pos2::new(start_x + 8.0, btn_rect.center().y),
                        theme.on_accent,
                    );
                    ui.painter().galley(
                        Pos2::new(start_x + 23.0, btn_rect.center().y - ts.size().y * 0.5),
                        ts,
                        theme.on_accent,
                    );
                    ui.painter().text(
                        Pos2::new(btn_rect.center().x, btn_rect.bottom() + 22.0),
                        Align2::CENTER_CENTER,
                        "或将图片拖到窗口中打开",
                        FontId::proportional(12.0),
                        theme.text_dim,
                    );
                    ui.painter().text(
                        Pos2::new(btn_rect.center().x, btn_rect.bottom() + 42.0),
                        Align2::CENTER_CENTER,
                        "JPG · PNG · GIF · WebP · BMP · TIFF · HEIC · RAW · SVG · PSD / PSB",
                        FontId::proportional(11.0),
                        theme.text_dim,
                    );
                    if br.clicked() {
                        if let Some(p) = crate::system::pick_image_file(ctx) {
                            self.open_path(p);
                        }
                    }
                }

                if let Some(f) = ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()))
                {
                    self.open_path(f);
                }
            });
    }

    /// 小地图是否显示：看图模式、有图、没弹窗/浮层，且图像显示尺寸超出画布。
    fn minimap_visible(&self, canvas: Rect, doc: &Arc<Doc>) -> bool {
        if self.show_thumbs || self.show_settings || self.mode != Mode::View {
            return false;
        }
        if self.resize_dlg.is_some() || self.save_dlg.is_some() || self.confirm_delete.is_some() {
            return false;
        }
        if self.wizard.is_some() {
            return false;
        }
        let dw = doc.width as f32 * self.cam.zoom;
        let dh = doc.height as f32 * self.cam.zoom;
        dw > canvas.width() + 1.0 || dh > canvas.height() + 1.0
    }

    /// 超窗小地图：角落显示整图缩略 + 当前视口矩形；点击/拖动把该位置移到画布中心。
    fn minimap_ui(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        canvas: Rect,
        doc: &Arc<Doc>,
        box_rect: Rect,
        img_rect: Rect,
    ) {
        let theme = self.theme;
        if self.minimap.is_none() {
            self.minimap = Some(make_minimap_texture(ctx, doc));
        }
        let mm_resp = ui.interact(box_rect, ui.id().with("minimap"), Sense::click_and_drag());
        if mm_resp.hovered() || mm_resp.dragged() {
            ctx.set_cursor_icon(if mm_resp.dragged() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        }
        let p = ui.painter().with_clip_rect(canvas);
        // 面板：与右键菜单/弹窗同一套「表面」语言（bar 底 + 1px border + 柔和阴影 + 圆角）
        p.rect_filled(
            box_rect.expand(1.0),
            Rounding::same(9.0),
            theme.shadow,
        );
        p.rect_filled(box_rect, Rounding::same(8.0), theme.bar);
        p.rect_stroke(box_rect, Rounding::same(8.0), Stroke::new(1.0, theme.border));
        if let Some(tex) = &self.minimap {
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            p.image(tex.id(), img_rect, uv, Color32::WHITE);
        }
        // 缩略图外沿细线
        p.rect_stroke(
            img_rect.expand(0.5),
            Rounding::ZERO,
            Stroke::new(1.0, theme.border.gamma_multiply(0.8)),
        );
        // 当前视口在整图上的位置
        let z = self.cam.zoom.max(1e-6);
        let vx0 = (-self.cam.offset[0] / z).clamp(0.0, doc.width as f32);
        let vy0 = (-self.cam.offset[1] / z).clamp(0.0, doc.height as f32);
        let vx1 = ((canvas.width() - self.cam.offset[0]) / z).clamp(0.0, doc.width as f32);
        let vy1 = ((canvas.height() - self.cam.offset[1]) / z).clamp(0.0, doc.height as f32);
        let sx = img_rect.width() / doc.width as f32;
        let sy = img_rect.height() / doc.height as f32;
        let v = Rect::from_min_max(
            Pos2::new(img_rect.left() + vx0 * sx, img_rect.top() + vy0 * sy),
            Pos2::new(img_rect.left() + vx1 * sx, img_rect.top() + vy1 * sy),
        );
        let v = v.intersect(img_rect);
        if v.width() > 0.5 && v.height() > 0.5 {
            // 视口矩形：外侧深色衬边 + 内侧白色亮框 + 半透明填充，任何底图上都清晰可辨
            p.rect_filled(v, Rounding::same(1.5), Color32::from_white_alpha(46));
            p.rect_stroke(v.expand(0.8), Rounding::same(2.0), Stroke::new(2.2, Color32::from_black_alpha(150)));
            p.rect_stroke(v, Rounding::same(1.5), Stroke::new(1.4, Color32::from_white_alpha(245)));
        }
        if mm_resp.dragged() || mm_resp.clicked() {
            if let Some(pos) = mm_resp.interact_pointer_pos() {
                let ix = ((pos.x - img_rect.left()) / img_rect.width()).clamp(0.0, 1.0) as f32
                    * doc.width as f32;
                let iy = ((pos.y - img_rect.top()) / img_rect.height()).clamp(0.0, 1.0) as f32
                    * doc.height as f32;
                // 让该点落在画布中心
                self.cam.offset[0] = canvas.width() * 0.5 - ix * self.cam.zoom;
                self.cam.offset[1] = canvas.height() * 0.5 - iy * self.cam.zoom;
                self.fit_mode = false;
                ctx.request_repaint();
            }
        }
    }

    /// ←/→ 切上一张/下一张（首尾循环）是否允许：看图模式、没在输入文字、没有弹窗 / 浮层 / 菜单 / 引导 / 确认框。
    fn arrow_nav_allowed(&self) -> bool {
        !self.typing()
            && !self.show_thumbs
            && !self.show_settings
            && self.mode == Mode::View
            && self.resize_dlg.is_none()
            && self.save_dlg.is_none()
            && self.wizard.is_none()
            && self.confirm_delete.is_none()
            && self.ctx_menu.is_none()
    }

    /// 右键菜单是否允许弹出：看图模式、有图、没有弹窗 / 浮层 / 引导。
    fn ctx_menu_allowed(&self) -> bool {
        self.doc.is_some()
            && self.mode == Mode::View
            && !self.show_thumbs
            && !self.show_settings
            && self.resize_dlg.is_none()
            && self.save_dlg.is_none()
            && self.confirm_delete.is_none()
            && self.wizard.is_none()
    }

    /// 是否正在文本输入（只有这些地方该让键盘快捷键退让）。
    /// 之前用 `ctx.wants_keyboard_input()` 做门禁，只要任何控件拿到焦点就会把
    /// Tab / 方向键全部吞掉，这正是「按 Tab 唤不出缩略图」的根因。
    fn typing(&self) -> bool {
        self.show_settings
            || self.resize_dlg.is_some()
            || self.save_dlg.is_some()
            || self.confirm_delete.is_some()
    }

    /// 打开底部缩略图画廊（当前项高亮，按需解码可见范围）。
    fn open_gallery(&mut self, ctx: &egui::Context) {
        self.show_thumbs = true;
        self.thumb_sel = self.index.min(self.files.len().saturating_sub(1));
        self.start_thumbs(ctx);
    }

    /// Tab / Space 的缩略图画廊开关（直接扫原始事件，不受 egui 焦点导航 consume 影响）：
    /// - 按住 Tab：按下即显示，按住期间一直显示，松开即隐藏；按得短（<400ms）等同点按，保留展示
    /// - 点按 Tab：已显示时再点按一次收起
    /// - Space：点按切换
    fn tab_keys(&mut self, ctx: &egui::Context) {
        if self.typing() || self.files.is_empty() || self.mode == Mode::Crop {
            return;
        }
        let (tab_pressed, tab_released, space_pressed, still_down) = ctx.input(|i| {
            let mut tp = false;
            let mut tr = false;
            let mut sp = false;
            for ev in &i.events {
                if let egui::Event::Key { key, pressed, repeat, modifiers, .. } = ev {
                    match key {
                        egui::Key::Tab if *pressed && !*repeat => tp = true,
                        egui::Key::Tab if !*pressed => tr = true,
                        egui::Key::Space if *pressed && !*repeat && !modifiers.any() => sp = true,
                        _ => {}
                    }
                }
            }
            let injected_hold = crate::TAB_HOLD_ACTIVE.load(std::sync::atomic::Ordering::Relaxed);
            (tp, tr, sp, (i.focused && i.keys_down.contains(&egui::Key::Tab)) || injected_hold)
        });
        if tab_pressed {
            // 把残留焦点交还，避免 Tab 之后继续在控件间跳转
            if let Some(id) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
            let was = self.show_thumbs;
            self.tab_hold = Some((Instant::now(), was));
            if !was {
                self.open_gallery(ctx);
            } else {
                self.thumb_sel = self.index.min(self.files.len().saturating_sub(1));
            }
        }
        if let Some((t0, was)) = self.tab_hold {
            if tab_released || !still_down {
                self.tab_hold = None;
                let is_tap = t0.elapsed().as_millis() < 400;
                // 原本已显示（点按切换）→ 收起；原本隐藏：点按 → 保留展示，长按松手 → 收起
                if was || !is_tap {
                    self.show_thumbs = false;
                }
            }
        }
        if space_pressed {
            if self.show_thumbs {
                self.show_thumbs = false;
            } else {
                self.open_gallery(ctx);
            }
        }
    }

    /// 打开缩略图浮层：只为可视行按需解码（虚拟化），不再一次全解。
    fn start_thumbs(&mut self, ctx: &egui::Context) {
        if self.files.is_empty() {
            return;
        }
        if self.thumbs.files_len != self.files.len() || self.thumbs.tx.is_none() {
            let files = self.files.clone();
            self.thumbs.reset(&files, Some(ctx.clone()), self.settings.plugin_enabled.clone());
        }
    }

    fn pump_tiles(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.load_rx {
            match rx.try_recv() {
                Ok(LoadMsg::Proxy(b)) => {
                    let (p, d) = *b;
                    self.install_proxy(p, d);
                }
                Ok(LoadMsg::Ok(b)) => {
                    let (p, d, plugin) = *b;
                    self.install_doc(p, d, plugin);
                }
                Ok(LoadMsg::Err(e)) => {
                    // 若已经显示代理图，保留它并提示高清解码失败，避免画面突然消失。
                    self.error = Some((e, Instant::now()));
                    self.load_rx = None;
                    self.loading_big = false;
                    self.proxy_pending = false;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.load_rx = None;
                    self.loading_big = false;
                    self.proxy_pending = false;
                }
                Err(_) => ctx.request_repaint(),
            }
        }
        let pool_arc = self.pool.clone();
        let device = self.rs.device.clone();
        let queue = self.rs.queue.clone();
        let frame_no = self.frame_no;
        let mut got = false;
        // 缩放期间每帧只收 1 块（否则 8×1MB 的格式转换 + 建纹理会把帧时间拉爆）；平时 4 块
        let resizing = self.resizing();
        let budget = if resizing { 1 } else { 4 };
        if let Some(w) = &mut self.worker {
            let results = w.poll(budget);
            if !results.is_empty() {
                let mut pool = pool_arc.lock().unwrap_or_else(|e| e.into_inner());
                for r in results {
                    pool.insert(&device, &queue, r.key, r.tw, r.th, &r.data, frame_no);
                }
                got = true;
            }
            if w.inflight_count() > 0 {
                // 瓦片线程还在算：稍后再收，不要空转满帧率重绘
                ctx.request_repaint_after(std::time::Duration::from_millis(if resizing { 12 } else { 4 }));
            }
        }
        if resizing {
            // 缩放还没停：等节流窗口结束后再补瓦片，这期间只维持窗口本身顺滑重绘
            let left = match self.resize_t {
                Some(t) => resize_debounce_ms().saturating_sub(t.elapsed().as_millis() as u64),
                None => 0,
            };
            ctx.request_repaint_after(std::time::Duration::from_millis(left.max(1)));
        }
        if got {
            ctx.request_repaint();
        }
    }

    fn zoom_at(&mut self, anchor: Pos2, factor: f32) {
        let old = self.cam.zoom;
        let new = (old * factor).clamp(0.01, 64.0);
        if (new - old).abs() < f32::EPSILON {
            return;
        }
        let ax = (anchor.x - self.canvas.left() - self.cam.offset[0]) / old;
        let ay = (anchor.y - self.canvas.top() - self.cam.offset[1]) / old;
        self.cam.zoom = new;
        self.cam.offset[0] = anchor.x - self.canvas.left() - ax * new;
        self.cam.offset[1] = anchor.y - self.canvas.top() - ay * new;
        self.fit_mode = false;
    }

    fn zoom_to(&mut self, z: f32) {
        self.fit_mode = false;
        let c = self.canvas.center();
        self.zoom_at(c, z / self.cam.zoom.max(1e-6));
    }

    // ---------------- 左右边缘浮动切图按钮 ----------------
    /// 看图界面左右两侧居中的「上一张 / 下一张」圆形浮动按钮：
    /// - 默认隐藏，鼠标移到窗口左/右边缘区域时淡入，移出后淡出；
    /// - 点击切换上一张 / 下一张（目录内循环）；
    /// - 只有一张图、裁切模式、有弹窗 / 浮层 / 右键菜单 / 引导时都不显示；
    /// - 只有圆形按钮范围内拦截点击，画布其它区域的点击 / 拖动 / 滚轮缩放不受影响。
    fn edge_nav(&mut self, ctx: &egui::Context) {
        let canvas = self.canvas;
        let ok = self.arrow_nav_allowed()
            && self.doc.is_some()
            && self.files.len() > 1
            && self.wizard.is_none();
        let ptr = ctx.input(|i| i.pointer.hover_pos());
        let in_band = |p: Pos2| {
            p.x >= canvas.left()
                && p.x <= canvas.right()
                && p.y >= canvas.top()
                && p.y <= canvas.bottom()
        };
        let near_l =
            ok && ptr.map(|p| in_band(p) && p.x <= canvas.left() + NAV_ZONE_W).unwrap_or(false);
        let near_r =
            ok && ptr.map(|p| in_band(p) && p.x >= canvas.right() - NAV_ZONE_W).unwrap_or(false);
        let a_l = ctx.animate_bool_with_time(egui::Id::new("edge_nav_l"), near_l, 0.14);
        let a_r = ctx.animate_bool_with_time(egui::Id::new("edge_nav_r"), near_r, 0.14);
        if !ok {
            return;
        }
        let theme = self.theme;
        let cy = canvas.center().y;
        let lrect = Rect::from_center_size(
            Pos2::new(canvas.left() + NAV_BTN_MARGIN + NAV_BTN_D * 0.5, cy),
            Vec2::splat(NAV_BTN_D),
        );
        let rrect = Rect::from_center_size(
            Pos2::new(canvas.right() - NAV_BTN_MARGIN - NAV_BTN_D * 0.5, cy),
            Vec2::splat(NAV_BTN_D),
        );
        let mut go_prev = false;
        let mut go_next = false;
        for (is_next, area_id, rect, alpha) in [
            (false, "edge_nav_left", lrect, a_l),
            (true, "edge_nav_right", rrect, a_r),
        ] {
            if alpha <= 0.01 {
                continue;
            }
            let theme = theme;
            let resp = egui::Area::new(egui::Id::new(area_id))
                .order(egui::Order::Middle)
                .fixed_pos(rect.min)
                .show(ctx, |ui| {
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(NAV_BTN_D), Sense::click());
                    let hovered = resp.hovered();
                    if hovered {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let p = ui.painter().with_clip_rect(ctx.screen_rect());
                    let round = Rounding::same(NAV_BTN_D * 0.5);
                    let mut sh = surface_shadow(&theme);
                    sh.offset = Vec2::new(0.0, 3.0);
                    sh.blur = 14.0;
                    sh.color = with_alpha(theme.shadow, alpha * 0.9);
                    p.add(sh.as_shape(r, round));
                    let fill = if hovered {
                        mix_color(theme.bar, theme.text, 0.10)
                    } else {
                        theme.bar
                    };
                    p.rect_filled(r, round, with_alpha(fill, alpha));
                    p.rect_stroke(
                        r,
                        round,
                        Stroke::new(1.0, with_alpha(theme.border, alpha)),
                    );
                    let fg = with_alpha(theme.text, alpha);
                    let s = Stroke::new(1.8, fg);
                    let c = r.center();
                    let hw = 5.8f32;
                    let ah = 5.2f32;
                    p.line_segment([Pos2::new(c.x - hw, c.y), Pos2::new(c.x + hw, c.y)], s);
                    if is_next {
                        p.line_segment(
                            [Pos2::new(c.x + hw, c.y), Pos2::new(c.x + hw - ah, c.y - ah)],
                            s,
                        );
                        p.line_segment(
                            [Pos2::new(c.x + hw, c.y), Pos2::new(c.x + hw - ah, c.y + ah)],
                            s,
                        );
                    } else {
                        p.line_segment(
                            [Pos2::new(c.x - hw, c.y), Pos2::new(c.x - hw + ah, c.y - ah)],
                            s,
                        );
                        p.line_segment(
                            [Pos2::new(c.x - hw, c.y), Pos2::new(c.x - hw + ah, c.y + ah)],
                            s,
                        );
                    }
                    resp
                });
            if resp.inner.clicked() {
                if is_next {
                    go_next = true;
                } else {
                    go_prev = true;
                }
            }
        }
        if go_prev {
            self.next(-1);
        }
        if go_next {
            self.next(1);
        }
    }

    // ---------------- 浮动工具条 + 状态行 ----------------
    fn toolbar(&mut self, ctx: &egui::Context) {
        // 真全屏看图：底部工具条与状态行自动隐藏，只显示图片（裁切等编辑模式除外）
        if self.fullscreen && self.mode == Mode::View {
            return;
        }
        // 设置弹窗 / 缩略图画廊 / 各类对话框出现时，浮动工具条与状态行让位
        if self.show_settings || self.show_thumbs {
            return;
        }
        // 裁切模式：工具全部收进同一条居中工具条
        if self.mode == Mode::Crop {
            self.crop_toolbar(ctx);
            return;
        }
        // 对话框打开时不显示浮动工具条，避免抢焦点
        if self.resize_dlg.is_some() || self.save_dlg.is_some() {
            return;
        }
        let theme = self.theme;
        let has_doc = self.doc.is_some();
        let can_step = self.files.len() > 1;
        let items: [ToolItem; 10] = [
            ToolItem { act: Act::Prev, icon: Icon::Prev, label: "上一张", hint: "上一张（←，目录内循环）", enabled: can_step },
            ToolItem { act: Act::Fit, icon: Icon::Fit, label: "适应窗口", hint: "适应窗口（0）", enabled: has_doc },
            ToolItem { act: Act::OneToOne, icon: Icon::Ratio, label: "1:1", hint: "1:1（1）", enabled: has_doc },
            ToolItem { act: Act::Rotate, icon: Icon::Rotate, label: "旋转", hint: "顺时针旋转 90°（Ctrl+Z 可撤销）", enabled: has_doc },
            ToolItem { act: Act::Flip, icon: Icon::Flip, label: "翻转", hint: "水平翻转（Ctrl+Z 可撤销）", enabled: has_doc },
            ToolItem { act: Act::Crop, icon: Icon::Crop, label: "裁切", hint: "裁切（进入后退 Esc 取消）", enabled: has_doc },
            ToolItem { act: Act::Resize, icon: Icon::Resize, label: "改尺寸", hint: "修改尺寸", enabled: has_doc },
            ToolItem { act: Act::SaveAs, icon: Icon::SaveAs, label: "另存为", hint: "另存为（永不覆盖原图）", enabled: has_doc },
            ToolItem { act: Act::Slideshow, icon: Icon::Play, label: "幻灯片", hint: "幻灯片", enabled: false },
            ToolItem { act: Act::Next, icon: Icon::Next, label: "下一张", hint: "下一张（→，目录内循环）", enabled: can_step },
        ];

        let avail = (ctx.screen_rect().width() - 32.0).max(120.0);
        let n_items = items.len() as f32;
        let full_w = n_items * 50.0 + 20.0;
        let icon_w = n_items * 38.0 + 20.0;
        let labels = avail >= full_w;
        let overflow = avail < icon_w;

        // 固定贴底：位置只由窗口尺寸决定，与图片位置、缩放比例完全无关。
        let screen = ctx.screen_rect();
        let bottom_gap = 12.0;

        let mut pending: Option<Act> = None;
        let bar_resp = egui::Area::new(egui::Id::new("floating_bar"))
            .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -bottom_gap))
            .order(egui::Order::Middle)
            .show(ctx, |ui| {
                surface_frame(&theme, R_SURF)
                    .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let keep = if overflow { items.len() - 3 } else { items.len() };
                            for (i, it) in items.iter().take(keep).enumerate() {
                                // 上一张 / 下一张分列两端：用 1px 竖线跟中间的功能组隔开
                                if i == 1 || i == items.len() - 1 {
                                    let (sr, _) = ui.allocate_exact_size(
                                        Vec2::new(9.0, 24.0),
                                        Sense::hover(),
                                    );
                                    ui.painter().rect_filled(
                                        Rect::from_min_size(
                                            Pos2::new(sr.center().x - 0.5, sr.center().y - 9.0),
                                            Vec2::new(1.0, 18.0),
                                        ),
                                        Rounding::ZERO,
                                        theme.card_border,
                                    );
                                }
                                if tool_button(ui, it, &theme, labels).clicked() && it.enabled {
                                    pending = Some(it.act);
                                }
                            }
                            if overflow {
                                ui.menu_button("⋯", |ui| {
                                    for it in items.iter().skip(keep) {
                                        let btn = ui.add_enabled(it.enabled, egui::Button::new(it.label));
                                        if btn.clicked() {
                                            pending = Some(it.act);
                                            ui.close_menu();
                                        }
                                    }
                                });
                            }
                        });
                    });
            });

        // 状态行固定在工具条正上方一行，同样只跟窗口走；空态不显示状态行
        if has_doc {
            let bar_rect = bar_resp.response.rect;
            let status_dy = bar_rect.top() - 4.0 - screen.bottom();
            egui::Area::new(egui::Id::new("status_line"))
                .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, status_dy))
                .order(egui::Order::Middle)
                .interactable(false)
                .show(ctx, |ui| {
                    // 只读状态文字必须单行，窗口再窄也不许换行
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(self.status_text())
                                .size(11.0)
                                .color(theme.text_dim),
                        )
                        .extend(),
                    );
                });
        }

        if let Some(a) = pending {
            match a {
                Act::Prev => self.next(-1),
                Act::Next => self.next(1),
                Act::Fit => self.fit_camera(),
                Act::OneToOne => self.zoom_to(1.0),
                Act::Rotate => {
                    self.push_op(Op::RotateCw);
                }
                Act::Flip => {
                    self.push_op(Op::FlipH);
                }
                Act::Crop => self.enter_crop(),
                Act::Resize => self.open_resize(),
                Act::SaveAs => {
                    // 没做任何编辑时也允许另存为（等于导出当前图为其它格式）
                    if self.ensure_base() {
                        self.open_saveas();
                    }
                }
                _ => {}
            }
        }
    }

// ---------------- 设置（独立居中弹窗：左侧分类导航 + 右侧分组卡片 + 底部操作栏） ----------------
    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        const CATS: [&str; 6] = ["常规", "文件关联", "外观", "插件", "快捷键", "关于"];
        let theme = self.theme;
        let screen = ctx.screen_rect();
        // 弹窗：宽不超过 820、高不超过 600，小窗口时按屏幕留边缩放
        let w = (screen.width() * 0.78).min(820.0).max(360.0).min(screen.width() - 40.0);
        let h = (screen.height() * 0.72).min(600.0).max(340.0).min(screen.height() - 40.0);
        let header_h = 52.0;
        let footer_h = 56.0;
        let side_w = 172.0;
        let mut close = false;
        let mut reset = false;

        // 遮罩层低于弹窗层（Foreground），只拦截输入、不关闭弹窗；避免被 egui 抬升后盖住弹窗
        egui::Area::new(egui::Id::new("settings_scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                ui.allocate_response(screen.size(), Sense::click_and_drag());
                ui.painter().rect_filled(screen, Rounding::ZERO, theme.scrim);
            });

        egui::Area::new(egui::Id::new("settings_modal"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(theme.modal())
                    .stroke(Stroke::new(1.0, theme.border))
                    .rounding(Rounding::same(R_SURF))
                    .shadow(surface_shadow(&theme))
                    .inner_margin(egui::Margin::same(0.0))
                    .show(ui, |ui| {
                        ui.set_width(w);
                        ui.set_height(h);
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        // 页头
                        ui.allocate_ui_with_layout(
                            Vec2::new(w, header_h),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.add_space(20.0);
                                let (ir, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                                match self.pick_icon_tex(20.0, ui.ctx().pixels_per_point()).cloned() {
                                    Some(t) => {
                                        ui.painter().image(
                                            t.id(),
                                            ir,
                                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                            Color32::WHITE,
                                        );
                                    }
                                    None => paint_app_icon(ui.painter(), ir, &theme),
                                }
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new("设置").size(16.0).strong().color(theme.text),
                                );
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new(format!("v{}", crate::APP_VERSION))
                                        .size(11.5)
                                        .color(theme.text_dim),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.add_space(12.0);
                                        if dialog_close_btn(ui, &theme) {
                                            close = true;
                                        }
                                    },
                                );
                            },
                        );
                        // 页头分割线
                        let sr = ui.available_rect_before_wrap();
                        ui.painter().rect_filled(
                            Rect::from_min_size(sr.min, Vec2::new(w, 1.0)),
                            Rounding::ZERO,
                            theme.border,
                        );
                        // 主体：左分类 + 右内容
                        let body_h = (h - header_h - footer_h - 1.0).max(120.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(w, body_h),
                            egui::Layout::left_to_right(egui::Align::Min),
                            |ui| {
                                ui.spacing_mut().item_spacing = Vec2::ZERO;
                                // 左侧导航
                                ui.allocate_ui_with_layout(
                                    Vec2::new(side_w, body_h),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.add_space(14.0);
                                        for (i, name) in CATS.iter().enumerate() {
                                            let sel = self.settings_cat == i;
                                            let (r, resp) = ui.allocate_exact_size(
                                                Vec2::new(side_w, 38.0),
                                                Sense::click(),
                                            );
                                            let item = Rect::from_min_size(
                                                Pos2::new(r.left() + 10.0, r.top() + 3.0),
                                                Vec2::new(side_w - 20.0, r.height() - 6.0),
                                            );
                                            if resp.hovered() {
                                                ui.ctx().set_cursor_icon(
                                                    egui::CursorIcon::PointingHand,
                                                );
                                            }
                                            if sel {
                                                ui.painter().rect_filled(
                                                    item,
                                                    Rounding::same(R_ITEM),
                                                    theme.accent_soft,
                                                );
                                                ui.painter().rect_filled(
                                                    Rect::from_min_size(
                                                        Pos2::new(item.left(), item.center().y - 8.0),
                                                        Vec2::new(3.0, 16.0),
                                                    ),
                                                    Rounding::same(1.5),
                                                    theme.accent,
                                                );
                                            } else if resp.hovered() {
                                                ui.painter().rect_filled(
                                                    item,
                                                    Rounding::same(R_ITEM),
                                                    theme.hover,
                                                );
                                            }
                                            let fg = if sel {
                                                theme.accent_text
                                            } else if resp.hovered() {
                                                theme.text
                                            } else {
                                                theme.text_dim
                                            };
                                            paint_set_nav_icon(
                                                ui.painter(),
                                                Pos2::new(item.left() + 22.0, item.center().y),
                                                i,
                                                fg,
                                            );
                                            ui.painter().text(
                                                Pos2::new(item.left() + 38.0, item.center().y),
                                                Align2::LEFT_CENTER,
                                                *name,
                                                FontId::proportional(13.0),
                                                fg,
                                            );
                                            if resp.clicked() {
                                                self.settings_cat = i;
                                            }
                                        }
                                    },
                                );
                                // 竖向分割线
                                let (vr, _) = ui.allocate_exact_size(
                                    Vec2::new(1.0, body_h),
                                    Sense::hover(),
                                );
                                ui.painter().rect_filled(vr, Rounding::ZERO, theme.border);
                                // 内容区
                                let content_w = (w - side_w - 1.0).max(200.0);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(content_w, body_h),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        egui::Frame::none()
                                            .inner_margin(egui::Margin {
                                                left: 22.0,
                                                right: 22.0,
                                                top: 0.0,
                                                bottom: 0.0,
                                            })
                                            .show(ui, |ui| {
                                                ui.set_width((content_w - 44.0).max(120.0));
                                                egui::ScrollArea::vertical()
                                                    .id_salt("settings_scroll")
                                                    .max_height(body_h)
                                                    .auto_shrink([false, false])
                                                    .show(ui, |ui| {
                                                        ui.add_space(16.0);
                                                        match self.settings_cat {
                                                            0 => self.cat_general(ui),
                                                            1 => self.assoc_section(ui),
                                                            2 => self.cat_appearance(ui),
                                                            3 => self.cat_plugins(ui),
                                                            4 => cat_shortcuts(ui, &theme),
                                                            _ => self.cat_about(ui),
                                                        }
                                                        ui.add_space(16.0);
                                                    });
                                            });
                                    },
                                );
                            },
                        );
                        // 底部操作栏
                        let fr = ui.available_rect_before_wrap();
                        ui.painter().rect_filled(
                            Rect::from_min_size(fr.min, Vec2::new(w, 1.0)),
                            Rounding::ZERO,
                            theme.border,
                        );
                        ui.allocate_ui_with_layout(
                            Vec2::new(w, footer_h),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.add_space(20.0);
                                ui.label(
                                    egui::RichText::new("修改立即生效并自动保存")
                                        .size(11.0)
                                        .color(theme.text_dim),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.add_space(16.0);
                                        if btn_primary(ui, "完成", &theme).clicked() {
                                            close = true;
                                        }
                                        ui.add_space(8.0);
                                        if btn_secondary(ui, "恢复默认", &theme).clicked() {
                                            reset = true;
                                        }
                                    },
                                );
                            },
                        );
                    });
            });
        if reset {
            let theme_str = self.settings.theme_str.clone();
            self.settings = Settings::default();
            self.settings.theme_str = theme_str;
            self.settings.first_run_done = true;
            let _ = self.settings.save();
            self.glass_on = false;
            self.win_saved_size = [0.0, 0.0];
            self.win_size_dirty_at = None;
            let _ = crate::glass::apply(crate::wndhook::hwnd(), false, false);
            self.theme = Theme::of(ThemeMode::parse(&self.settings.theme_str));
            self.theme.apply(ctx);
            ctx.request_repaint();
        }
        // 弹窗只由自身的关闭 / 完成按钮关闭，点遮罩或按 Esc 都不关闭
        if close {
            self.show_settings = false;
        }
    }

    fn cat_general(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme;
        set_section_label(ui, &theme, "缓存与解码");
        set_card(ui, &theme, |ui| {
            let mut mb = self.settings.cache_mb as f32;
            if set_slider_row(ui, &theme, "瓦片纹理池上限", &mut mb, 128.0, 2048.0, 16.0, " MB") {
                self.settings.cache_mb = mb.round() as u64;
                let _ = self.settings.save();
            }
            set_divider(ui, &theme);
            let mut mp = self.settings.max_decode_mp as f32;
            if set_slider_row(ui, &theme, "单图解码上限", &mut mp, 32.0, 800.0, 8.0, " MP") {
                self.settings.max_decode_mp = mp.round() as u32;
                let _ = self.settings.save();
            }
            ui.add_space(6.0);
            set_hint(ui, &theme, "瓦片池越大，来回切换大图越顺滑，占用内存越多；超过解码上限的图片会提示并拒绝打开。像素缓冲超过 512 MB 的超大图会先显示低分辨率预览，再映射到临时文件打开，关闭或切图后自动清理。");
        });
        set_section_label(ui, &theme, "打开");
        set_card(ui, &theme, |ui| {
            let mut fit = self.settings.fit_on_open;
            if set_toggle_row(
                ui,
                &theme,
                "打开时自动适应窗口",
                "打开图片后缩放到完整显示在画布内（不放大超过 100%）；关闭后以 100% 打开",
                &mut fit,
                true,
            ) {
                self.settings.fit_on_open = fit;
                let _ = self.settings.save();
            }
        });
        set_section_label(ui, &theme, "存储位置");
        set_card(ui, &theme, |ui| {
            let (r, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
            ui.painter().text(
                Pos2::new(r.left() + 1.0, r.center().y - 8.0),
                Align2::LEFT_CENTER,
                "设置文件",
                FontId::proportional(13.0),
                theme.text,
            );
            let path = crate::settings::path().display().to_string();
            ui.painter().with_clip_rect(r).text(
                Pos2::new(r.left() + 1.0, r.center().y + 9.0),
                Align2::LEFT_CENTER,
                path,
                FontId::proportional(11.0),
                theme.text_dim,
            );
        });
    }

    fn cat_appearance(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme;
        let cur = self.theme_pref();
        let mut pick = cur;
        set_section_label(ui, &theme, "主题");
        set_card(ui, &theme, |ui| {
            let modes = [ThemeMode::System, ThemeMode::Dark, ThemeMode::Light];
            let labels: Vec<&str> = modes.iter().map(|m| m.label()).collect();
            let sel = match cur {
                ThemeMode::System => 0,
                ThemeMode::Dark => 1,
                ThemeMode::Light => 2,
            };
            if let Some(i) = set_segmented(ui, &theme, &labels, sel) {
                pick = modes[i];
            }
            ui.add_space(10.0);
            let eff = if theme.is_light() { "浅色" } else { "深色" };
            let note = match pick {
                ThemeMode::System => format!("跟随 Windows 的应用主题；当前生效：{eff}。"),
                ThemeMode::Dark => "始终使用深色主题。".to_string(),
                ThemeMode::Light => "始终使用浅色主题。".to_string(),
            };
            set_hint(ui, &theme, &note);
        });
        if pick != cur {
            self.set_theme_pref(ui.ctx(), pick);
        }
        // 窗口背景：玻璃效果（系统亚克力 / 模糊）
        set_section_label(ui, &theme, "窗口背景");
        let mut want_glass = self.glass_on && self.settings.glass;
        let mut glass_clicked = false;
        let glass_possible = self.glass_possible;
        set_card(ui, &theme, |ui| {
            let sub = if glass_possible {
                "主窗口背景使用系统玻璃（亚克力 / 模糊）效果，面板与空白区域透出背景模糊；图片内容不受影响"
            } else {
                self.glass_note.unwrap_or("当前环境不支持玻璃效果")
            };
            let mut v = want_glass;
            if set_toggle_row(ui, &theme, "玻璃效果", sub, &mut v, glass_possible) {
                want_glass = v;
                glass_clicked = true;
            }
        });
        if glass_possible {
            set_hint(
                ui,
                &theme,
                "开启后立即生效并自动保存：Windows 11 使用亚克力，Windows 10 使用窗口模糊，全屏与最大化同样生效。",
            );
        } else {
            set_hint(ui, &theme, "当前环境不支持玻璃效果（需 Windows 10 1809 及以上、桌面合成开启且后端支持透明合成）。");
        }
        ui.add_space(6.0);
        if glass_clicked {
            self.set_glass(ui.ctx(), want_glass);
        }
        set_section_label(
            ui,
            &theme,
            &format!("界面预览（{}）", if theme.is_light() { "浅色" } else { "深色" }),
        );
        set_card(ui, &theme, |ui| {
            paint_theme_preview(ui, &theme);
        });
    }

    fn cat_plugins(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme;
        let mut changes: Vec<(String, bool)> = Vec::new();
        set_section_label(ui, &theme, "已加载插件");
        if self.plugins.plugins.is_empty() {
            set_card(ui, &theme, |ui| {
                let (r, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 48.0), Sense::hover());
                ui.painter().text(
                    Pos2::new(r.left() + 1.0, r.center().y - 9.0),
                    Align2::LEFT_CENTER,
                    "未发现插件",
                    FontId::proportional(13.0),
                    theme.text,
                );
                ui.painter().text(
                    Pos2::new(r.left() + 1.0, r.center().y + 9.0),
                    Align2::LEFT_CENTER,
                    "将插件放入 plugins\\<id>\\plugin.toml 后重启即可加载",
                    FontId::proportional(11.0),
                    theme.text_dim,
                );
            });
        } else {
            set_card(ui, &theme, |ui| {
                for (i, p) in self.plugins.plugins.iter().enumerate() {
                    if i > 0 {
                        set_divider(ui, &theme);
                    }
                    let mut on = self.settings.plugin_on(&p.manifest.id, p.manifest.enabled_by_default);
                    let sub = format!("v{} · {}", p.manifest.version, p.manifest.kind);
                    if set_toggle_row(ui, &theme, &p.manifest.name, &sub, &mut on, true) {
                        changes.push((p.manifest.id.clone(), on));
                    }
                }
            });
        }
        for (id, on) in changes {
            self.settings.plugin_enabled.insert(id.clone(), on);
            // 立即生效，无需重启：插件宿主里的启用状态同步更新。
            for p in &mut self.plugins.plugins {
                if p.manifest.id == id {
                    p.enabled = on;
                }
            }
            let _ = self.settings.save();
        }
        if !self.plugins.skipped.is_empty() {
            set_section_label(ui, &theme, "已跳过");
            set_card(ui, &theme, |ui| {
                for (i, (id, why)) in self.plugins.skipped.iter().enumerate() {
                    if i > 0 {
                        set_divider(ui, &theme);
                    }
                    let (r, _) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), 28.0),
                        Sense::hover(),
                    );
                    ui.painter().text(
                        Pos2::new(r.left() + 1.0, r.center().y),
                        Align2::LEFT_CENTER,
                        format!("{id}：{why}"),
                        FontId::proportional(12.0),
                        theme.text_dim,
                    );
                }
            });
        }
    }
    fn update_tick(&mut self, ctx: &egui::Context) {
        let mut events: Vec<UpdateEvent> = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = &self.upd.rx {
            loop {
                match rx.try_recv() {
                    Ok(e) => events.push(e),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        for ev in events {
            match ev {
                UpdateEvent::Checked(res) => {
                    self.upd.rx = None;
                    match res {
                        Ok(Some(info)) => {
                            self.upd.info = Some(info);
                            self.upd.status = UpdateStatus::Available;
                        }
                        Ok(None) => {
                            self.upd.info = None;
                            self.upd.status = UpdateStatus::UpToDate;
                        }
                        Err(e) => {
                            self.upd.info = None;
                            self.upd.status = UpdateStatus::Error(e);
                        }
                    }
                }
                UpdateEvent::DownloadProgress { downloaded, total } => {
                    self.upd.status = UpdateStatus::Downloading { downloaded, total };
                }
                UpdateEvent::Downloaded(res) => {
                    self.upd.rx = None;
                    match res {
                        Ok(path) => self.upd.status = UpdateStatus::Downloaded(path),
                        Err(e) => self.upd.status = UpdateStatus::DownloadFailed(e),
                    }
                }
            }
        }
        if disconnected && self.upd.rx.is_some() {
            self.upd.rx = None;
            match self.upd.status {
                UpdateStatus::Checking => {
                    self.upd.status = UpdateStatus::Error("更新检查意外中断".into())
                }
                UpdateStatus::Downloading { .. } => {
                    self.upd.status = UpdateStatus::DownloadFailed("下载意外中断".into())
                }
                _ => {}
            }
        }
        if self.upd.rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
    }

    fn start_update_check(&mut self, ctx: &egui::Context) {
        if self.upd.rx.is_some() {
            return;
        }
        self.upd.status = UpdateStatus::Checking;
        self.upd.info = None;
        let (tx, rx) = channel();
        self.upd.rx = Some(rx);
        let current = crate::APP_VERSION.to_string();
        std::thread::spawn(move || {
            let res = crate::update::check_latest(&current);
            let _ = tx.send(UpdateEvent::Checked(res));
        });
        ctx.request_repaint();
        ctx.request_repaint_after(std::time::Duration::from_millis(120));
    }

    fn start_update_download(&mut self, ctx: &egui::Context) {
        if self.upd.rx.is_some() {
            return;
        }
        let Some(info) = self.upd.info.clone() else { return };
        let Some(url) = info.asset_url.clone() else {
            crate::system::open_url(&info.page_url);
            return;
        };
        let file_name = info
            .asset_name
            .clone()
            .unwrap_or_else(|| format!("SimplePicViewer-Setup-{}.exe", info.version));
        let (tx, rx) = channel();
        self.upd.rx = Some(rx);
        self.upd.status = UpdateStatus::Downloading { downloaded: 0, total: None };
        std::thread::spawn(move || {
            let res = crate::update::download_file(&url, &file_name, |downloaded, total| {
                let _ = tx.send(UpdateEvent::DownloadProgress { downloaded, total });
            });
            let _ = tx.send(UpdateEvent::Downloaded(res));
        });
        ctx.request_repaint();
        ctx.request_repaint_after(std::time::Duration::from_millis(120));
    }

    fn run_update_installer(&mut self, ctx: &egui::Context, path: &std::path::Path) {
        crate::log_line(&format!("[update] launch installer {}", path.display()));
        crate::system::open_file_external(path);
        // 先退出当前程序释放 exe 文件锁，安装器随后覆盖升级。
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn cat_about(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme;
        let icon_tex = self.pick_icon_tex(44.0, ui.ctx().pixels_per_point()).cloned();
        let mut do_check = false;
        let mut do_download = false;
        let mut do_install: Option<PathBuf> = None;
        let mut open_url: Option<String> = None;

        set_section_label(ui, &theme, "应用");
        set_card(ui, &theme, |ui| {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let (ir, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
                match &icon_tex {
                    Some(t) => {
                        ui.painter().image(
                            t.id(),
                            ir,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    None => paint_app_icon(ui.painter(), ir, &theme),
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(
                        egui::RichText::new("简单图片查看器")
                            .size(16.0)
                            .strong()
                            .color(theme.text),
                    );
                    ui.label(
                        egui::RichText::new(format!("版本 v{}", crate::APP_VERSION))
                            .size(12.0)
                            .color(theme.accent_text),
                    );
                    ui.label(
                        egui::RichText::new("纯 Rust 原生实现的 Windows 桌面图片查看器")
                            .size(11.5)
                            .color(theme.text_dim),
                    );
                });
            });
            ui.add_space(2.0);
        });

        set_section_label(ui, &theme, "更新");
        set_card(ui, &theme, |ui| {
            ui.add_space(2.0);
            let (title, detail): (String, String) = match &self.upd.status {
                UpdateStatus::Idle => (
                    "检查是否有新版本".into(),
                    "从 Gitee / GitHub Releases 获取最新版本；有安装包时可直接下载并安装。".into(),
                ),
                UpdateStatus::Checking => ("正在检查更新…".into(), String::new()),
                UpdateStatus::UpToDate => (
                    "已是最新版本".into(),
                    format!("当前版本 v{}", crate::APP_VERSION),
                ),
                UpdateStatus::Available => {
                    let info = self.upd.info.as_ref();
                    (
                        format!(
                            "发现新版本 v{}",
                            info.map(|i| i.version.as_str()).unwrap_or("?")
                        ),
                        match info {
                            Some(i) if !i.notes.is_empty() => {
                                format!("来源：{} Releases\n{}", i.source, i.notes)
                            }
                            Some(i) => format!("来源：{} Releases", i.source),
                            None => String::new(),
                        },
                    )
                }
                UpdateStatus::Error(e) => ("检查更新失败".into(), e.clone()),
                UpdateStatus::Downloading { downloaded, total } => {
                    let detail = match total {
                        Some(t) if *t > 0 => format!(
                            "已下载 {:.1} / {:.1} MB（{}%）",
                            *downloaded as f64 / 1048576.0,
                            *t as f64 / 1048576.0,
                            (*downloaded * 100 / *t).min(100)
                        ),
                        _ => format!("已下载 {:.1} MB", *downloaded as f64 / 1048576.0),
                    };
                    ("正在下载更新…".into(), detail)
                }
                UpdateStatus::Downloaded(_) => (
                    "更新已下载".into(),
                    "点击“安装更新”后将退出当前程序并启动安装程序。".into(),
                ),
                UpdateStatus::DownloadFailed(e) => ("下载失败".into(), e.clone()),
            };
            ui.label(egui::RichText::new(title).size(13.0).color(theme.text));
            if !detail.is_empty() {
                ui.add_space(3.0);
                ui.label(egui::RichText::new(detail).size(11.0).color(theme.text_dim));
            }
            if let UpdateStatus::Downloading { downloaded, total } = &self.upd.status {
                let ratio = match total {
                    Some(t) if *t > 0 => (*downloaded as f32 / *t as f32).clamp(0.0, 1.0),
                    _ => 0.0,
                };
                ui.add_space(8.0);
                let (r, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 6.0),
                    Sense::hover(),
                );
                ui.painter().rect_filled(r, Rounding::same(3.0), theme.control);
                if ratio > 0.0 {
                    ui.painter().rect_filled(
                        Rect::from_min_size(
                            r.min,
                            Vec2::new(r.width() * ratio, r.height()),
                        ),
                        Rounding::same(3.0),
                        theme.accent_fill,
                    );
                }
            }
            ui.add_space(9.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                match &self.upd.status {
                    UpdateStatus::Idle | UpdateStatus::UpToDate | UpdateStatus::Error(_) => {
                        if btn_primary(ui, "检查更新", &theme).clicked() {
                            do_check = true;
                        }
                    }
                    UpdateStatus::Checking | UpdateStatus::Downloading { .. } => {}
                    UpdateStatus::Available => {
                        let has_asset = self
                            .upd
                            .info
                            .as_ref()
                            .map(|i| i.asset_url.is_some())
                            .unwrap_or(false);
                        if has_asset {
                            if btn_primary(ui, "下载并安装", &theme).clicked() {
                                do_download = true;
                            }
                            if btn_secondary(ui, "打开发行版页", &theme).clicked() {
                                open_url = self.upd.info.as_ref().map(|i| i.page_url.clone());
                            }
                        } else if btn_primary(ui, "打开发行版页", &theme).clicked() {
                            open_url = self.upd.info.as_ref().map(|i| i.page_url.clone());
                        }
                        if btn_secondary(ui, "重新检查", &theme).clicked() {
                            do_check = true;
                        }
                    }
                    UpdateStatus::Downloaded(path) => {
                        if btn_primary(ui, "安装更新", &theme).clicked() {
                            do_install = Some(path.clone());
                        }
                        if btn_secondary(ui, "打开发行版页", &theme).clicked() {
                            open_url = self.upd.info.as_ref().map(|i| i.page_url.clone());
                        }
                    }
                    UpdateStatus::DownloadFailed(_) => {
                        if btn_primary(ui, "重试下载", &theme).clicked() {
                            do_download = true;
                        }
                        if btn_secondary(ui, "打开发行版页", &theme).clicked() {
                            open_url = self.upd.info.as_ref().map(|i| i.page_url.clone());
                        }
                        if btn_secondary(ui, "检查更新", &theme).clicked() {
                            do_check = true;
                        }
                    }
                }
            });
            ui.add_space(2.0);
        });

        set_section_label(ui, &theme, "项目与反馈");
        set_card(ui, &theme, |ui| {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if btn_secondary(ui, "Gitee 仓库", &theme).clicked() {
                    open_url = Some(crate::update::GITEE_REPO_PAGE.into());
                }
                if btn_secondary(ui, "GitHub 仓库", &theme).clicked() {
                    open_url = Some(crate::update::GITHUB_REPO_PAGE.into());
                }
            });
            ui.add_space(7.0);
            ui.label(
                egui::RichText::new(format!(
                    "{}  ·  {}",
                    crate::update::GITEE_REPO,
                    crate::update::GITHUB_REPO
                ))
                .size(11.0)
                .color(theme.text_dim),
            );
        });

        set_section_label(ui, &theme, "开源协议");
        set_card(ui, &theme, |ui| {
            ui.add_space(2.0);
            ui.label(egui::RichText::new("MIT License").size(13.0).color(theme.text));
            ui.add_space(3.0);
            ui.label(
                egui::RichText::new("Copyright (c) 2026 976112643")
                    .size(11.0)
                    .color(theme.text_dim),
            );
            ui.add_space(3.0);
            ui.label(
                egui::RichText::new("本项目基于 MIT 协议开源，第三方组件遵循各自许可。")
                    .size(11.0)
                    .color(theme.text_dim),
            );
        });

        if do_check {
            self.start_update_check(ui.ctx());
        }
        if do_download {
            self.start_update_download(ui.ctx());
        }
        if let Some(path) = do_install {
            self.run_update_installer(ui.ctx(), &path);
        }
        if let Some(url) = open_url {
            if !url.is_empty() {
                crate::system::open_url(&url);
            }
        }
    }

    /// 文件关联分区：分组卡片（首行三态全选 + 每组一行右侧当前默认程序）。
    fn assoc_section(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme;
        let groups = crate::assoc::FORMAT_GROUPS;
        let exts = self.settings.assoc_exts.clone();
        let total = groups.len();
        let sel = groups
            .iter()
            .filter(|g| g.exts.iter().all(|e| exts.iter().any(|x| x == e)))
            .count();
        let all_state = if sel == 0 {
            Tri::Off
        } else if sel == total {
            Tri::On
        } else {
            Tri::Mixed
        };
        let mut pending: Option<Vec<String>> = None;

        set_section_label(ui, &theme, "格式");
        set_card(ui, &theme, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                if check_square(ui, all_state, "全选", &theme).clicked() {
                    pending = Some(if all_state == Tri::On {
                        Vec::new()
                    } else {
                        groups.iter().flat_map(|g| g.exts.iter().map(|e| e.to_string())).collect()
                    });
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new(format!("已选 {} / {}", sel, total))
                            .size(11.5)
                            .color(theme.text_dim),
                    );
                });
            });
            for g in groups {
                set_divider(ui, &theme);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let on = g.exts.iter().all(|e| exts.iter().any(|x| x == e));
                    let st = if on {
                        Tri::On
                    } else if g.exts.iter().any(|e| exts.iter().any(|x| x == e)) {
                        Tri::Mixed
                    } else {
                        Tri::Off
                    };
                    let label = format!(
                        "{}（{}）",
                        g.label,
                        g.exts.iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join("/")
                    );
                    if check_square(ui, st, &label, &theme).clicked() {
                        let mut e2 = exts.clone();
                        if on {
                            e2.retain(|x| !g.exts.contains(&x.as_str()));
                        } else {
                            for e in g.exts {
                                if !e2.iter().any(|x| x == e) {
                                    e2.push((*e).to_string());
                                }
                            }
                        }
                        pending = Some(e2);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(2.0);
                        ui.label(
                            egui::RichText::new(crate::assoc::current_default_label(g.exts))
                                .size(11.0)
                                .color(theme.text_dim),
                        );
                    });
                });
            }
        });

        set_section_label(ui, &theme, "说明");
        set_card(ui, &theme, |ui| {
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new(
                    "勾选 = 注册为本程序可处理的格式（ProgID、右键菜单、打开方式列表）；是否设为默认由你在系统「默认应用」里确认。",
                )
                .size(11.0)
                .color(theme.text_dim),
            );
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(
                    "Windows 10/11 不允许程序替代用户改默认：点下方按钮打开系统「默认应用」，在「按应用设置默认值」里选择「简单图片查看器」并设为默认即可；Windows 11 会直接打开本应用的设置页。",
                )
                .size(11.0)
                .color(theme.danger_text),
            );
            ui.add_space(2.0);
        });

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let label = format!("打开默认应用设置（已选 {} 项）…", sel);
            if btn_primary(ui, &label, &theme).clicked() {
                self.launch_assoc_dialog();
            }
        });
        if let Some(e2) = pending {
            self.apply_assoc(e2);
        }
    }

    fn apply_assoc(&mut self, new_exts: Vec<String>) {
        let old = self.settings.assoc_exts.clone();
        let removed: Vec<String> = old.iter().filter(|e| !new_exts.contains(e)).cloned().collect();
        self.settings.assoc_exts = new_exts.clone();
        let _ = self.settings.save();
        let exe = std::env::current_exe().unwrap_or_default();
        if removed.is_empty() {
            if let Err(e) = crate::assoc::register(&exe, &self.settings.assoc_exts) {
                self.error = Some((format!("注册失败：{e}"), Instant::now()));
            }
        } else {
            let (r, still) = crate::assoc::unregister(&exe, &new_exts, &removed);
            if let Err(e) = r {
                self.error = Some((format!("清理注册失败：{e}"), Instant::now()));
            } else if !still.is_empty() {
                self.error = Some((
                    format!(
                        "已取消 .{} 注册；但本程序仍是它们的当前默认，需到系统「默认应用」里改回",
                        still.join("/")
                    ),
                    Instant::now(),
                ));
            }
        }
    }

    fn launch_assoc_dialog(&mut self) {
        let exe = std::env::current_exe().unwrap_or_default();
        if let Err(e) = crate::assoc::register(&exe, &self.settings.assoc_exts) {
            self.error = Some((format!("注册失败：{e}"), Instant::now()));
            return;
        }
        crate::assoc::open_default_apps_settings();
        self.settings.assoc_prompted = true;
        let _ = self.settings.save();
    }

    // ---------------- 首次启动引导 ----------------
    fn wizard_ui(&mut self, ctx: &egui::Context) {
        let Some(step) = self.wizard else { return };
        let theme = self.theme;
        let icon_tex = self.pick_icon_tex(32.0, ctx.pixels_per_point()).cloned();
        let mut next = false;
        let mut back = false;
        let mut finish = false;
        // 遮罩只拦截输入，不关闭引导卡片
        egui::Area::new(egui::Id::new("wizard_scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(Pos2::ZERO)
            .show(ctx, |ui| {
                ui.allocate_response(ctx.screen_rect().size(), Sense::click_and_drag());
                ui.painter().rect_filled(ctx.screen_rect(), Rounding::ZERO, theme.scrim);
            });
        egui::Area::new(egui::Id::new("wizard_card"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(theme.overlay())
                    .stroke(Stroke::new(1.0, theme.border))
                    .rounding(Rounding::same(R_SURF))
                    .inner_margin(egui::Margin::symmetric(18.0, 16.0))
                    .shadow(surface_shadow(&theme))
                    .show(ui, |ui| {
                ui.set_width(430.0);
                let head = |ui: &mut egui::Ui, s: &str| {
                    ui.label(egui::RichText::new(s).size(15.0).strong().color(theme.text));
                };
                match step {
                    0 => {
                        ui.horizontal(|ui| {
                            let (ir, _) =
                                ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                            match &icon_tex {
                                Some(t) => {
                                    ui.painter().image(
                                        t.id(),
                                        ir,
                                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                        Color32::WHITE,
                                    );
                                }
                                None => paint_app_icon(ui.painter(), ir, &theme),
                            }
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.add_space(6.0);
                                head(ui, "欢迎使用简单图片查看器");
                            });
                        });
                        ui.add_space(10.0);
                        for line in [
                            "拖入图片，或按 Ctrl+O 打开",
                            "滚轮缩放 · 拖动平移 · ← → 切换",
                            "按 Tab 查看同目录图片",
                            "编辑结果另存为副本，原图不改动",
                        ] {
                            ui.label(
                                egui::RichText::new(format!("·  {line}"))
                                    .size(12.0)
                                    .color(theme.text),
                            );
                        }
                    }
                    1 => {
                        head(ui, "设为默认图片查看器（可选）");
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(
                                "点下方按钮会打开系统「默认应用」设置页。在「按应用设置默认值」里选择「简单图片查看器」，把图片格式设为默认即可；Windows 11 会直接打开本应用的设置页。",
                            )
                            .size(12.0)
                            .color(theme.text),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(
                                "安装包已登记 .jpg / .jpeg / .png / .gif / .webp / .bmp / .tif / .tiff / .heic / .heif / .psd / .psb 及 RAW 格式；系统要求由你亲自确认，程序不能替你修改默认。",
                            )
                            .size(11.0)
                            .color(theme.text_dim),
                        );
                        ui.add_space(8.0);
                        if btn_secondary(ui, "打开系统「默认应用」设置", &theme).clicked() {
                            self.launch_assoc_dialog();
                        }
                    }
                    _ => {
                        head(ui, "就绪了");
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new("主题、文件关联、插件都可以在设置里修改。")
                                .size(12.0)
                                .color(theme.text),
                        );
                    }
                }
                ui.add_space(14.0);
                let r = ui.available_rect_before_wrap();
                ui.painter().rect_filled(
                    Rect::from_min_size(r.min, Vec2::new(r.width(), 1.0)),
                    Rounding::ZERO,
                    theme.border,
                );
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let last = step >= 2;
                    let main_label = if last { "开始使用" } else { "下一步" };
                    if btn_primary(ui, main_label, &theme).clicked() {
                        if last {
                            finish = true;
                        } else {
                            next = true;
                        }
                    }
                    ui.add_space(4.0);
                    let ghost = |ui: &mut egui::Ui, label: &str| -> bool {
                        let galley = ui.fonts(|f| {
                            f.layout_no_wrap(
                                label.to_owned(),
                                FontId::proportional(12.5),
                                theme.text_dim,
                            )
                        });
                        let w = (galley.size().x + 24.0).max(64.0);
                        let (r, resp) =
                            ui.allocate_exact_size(Vec2::new(w, CTRL_H), Sense::click());
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            ui.painter().rect_filled(r, Rounding::same(R_CTRL), theme.hover);
                        }
                        ui.painter().galley(
                            Pos2::new(
                                r.center().x - galley.size().x * 0.5,
                                r.center().y - galley.size().y * 0.5,
                            ),
                            galley,
                            theme.text_dim,
                        );
                        resp.clicked()
                    };
                    if step > 0 && ghost(ui, "上一步") {
                        back = true;
                    }
                    if !last && ghost(ui, "跳过") {
                        finish = true;
                    }
                });
                    });
            });
        if next {
            self.wizard = Some(step + 1);
        }
        if back {
            self.wizard = Some(step.saturating_sub(1));
        }
        if finish {
            self.wizard = None;
            self.settings.first_run_done = true;
            let _ = self.settings.save();
        }
    }

    // ---------------- 缩略图浮层（居中圆弧面板 + 自适应网格 + 虚拟化） ----------------
    /// 底部一排缩略图画廊（Tab 折叠/展开）：按住 Tab 期间常驻，松开隐藏；点按切换。
    fn thumbs_overlay(&mut self, ctx: &egui::Context) {
        if !self.show_thumbs {
            return;
        }
        let theme = self.theme;
        let screen = ctx.screen_rect();
        let n = self.files.len();
        if n == 0 {
            self.show_thumbs = false;
            return;
        }

        // 底部横向画廊：单元格固定，可视列按需解码；整体贴底居中
        let cell_w = 104.0;
        let cell_h = 86.0;
        let gap = 8.0;
        let pad_x = 10.0;
        let pad_y = 8.0;
        let content_w = (n as f32) * (cell_w + gap) - gap;
        let panel_w = (content_w + pad_x * 2.0).min(screen.width() - 32.0);
        let panel_h = cell_h + pad_y * 2.0;
        let panel_rect = Rect::from_min_size(
            Pos2::new(screen.center().x - panel_w * 0.5, screen.bottom() - 14.0 - panel_h),
            Vec2::new(panel_w, panel_h),
        );

        let mut open_idx: Option<usize> = None;
        let mut close = false;
        let mut hover_sel: Option<usize> = None;

        let files = std::mem::take(&mut self.files);
        let cache = std::mem::take(&mut self.thumbs.cache);
        let cur = self.index;
        let sel_now = self.thumb_sel.min(n - 1);
        let need_scroll = self.thumbs.need_scroll;
        let mut reqs: Vec<usize> = Vec::new();

        egui::Area::new(egui::Id::new("thumbs_gallery"))
            .order(egui::Order::Foreground)
            .fixed_pos(panel_rect.min)
            .show(ctx, |ui| {
                let mut frame = surface_frame(&theme, R_SURF).inner_margin(egui::Margin::symmetric(pad_x, pad_y));
                frame.show(ui, |ui| {
                    ui.set_max_width(panel_w - pad_x * 2.0);
                    egui::ScrollArea::horizontal()
                        .id_salt("thumbs_hscroll")
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .auto_shrink([false, false])
                        .max_height(cell_h)
                        .min_scrolled_height(cell_h)
                        .show_viewport(ui, |ui, vp| {
                            let (_, _) = ui.allocate_space(Vec2::new(content_w, cell_h));
                            let origin = ui.min_rect().min;
                            let step = cell_w + gap;
                            let first = ((vp.min.x / step).floor() as isize - 1).max(0) as usize;
                            let last = (((vp.max.x / step).ceil() as usize) + 1).min(n);
                            for i in first..last {
                                let cell = Rect::from_min_size(
                                    origin + Vec2::new(i as f32 * step, 0.0),
                                    Vec2::new(cell_w, cell_h),
                                );
                                let resp = ui.interact(
                                    cell,
                                    egui::Id::new(("thumb_cell", i)),
                                    Sense::click(),
                                );
                                let is_cur = i == cur;
                                let is_sel = i == sel_now;
                                let bg = if is_cur || resp.hovered() {
                                    theme.hover
                                } else {
                                    theme.bar
                                };
                                ui.painter().rect_filled(cell, Rounding::same(R_ITEM), bg);
                                if is_cur {
                                    ui.painter().rect_stroke(
                                        cell,
                                        Rounding::same(R_ITEM),
                                        Stroke::new(2.0, theme.accent),
                                    );
                                } else if is_sel {
                                    // Enter / 方向键光标：淡框，避免误认为多选
                                    ui.painter().rect_stroke(
                                        cell,
                                        Rounding::same(R_ITEM),
                                        Stroke::new(1.0, theme.accent.gamma_multiply(0.55)),
                                    );
                                }
                                if resp.hovered() {
                                    hover_sel = Some(i);
                                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                let img_rect = Rect::from_min_size(
                                    cell.min + Vec2::new(8.0, 6.0),
                                    Vec2::new(cell_w - 16.0, 58.0),
                                );
                                match cache.get(&i) {
                                    Some(tex) => {
                                        let sz = tex.size_vec2();
                                        let scale = (img_rect.width() / sz.x)
                                            .min(img_rect.height() / sz.y);
                                        let draw =
                                            Rect::from_center_size(img_rect.center(), sz * scale);
                                        ui.painter().image(
                                            tex.id(),
                                            draw,
                                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                            Color32::WHITE,
                                        );
                                    }
                                    None => {
                                        // 未解码：先占位，同时登记请求（虚拟化：只请求可视列）
                                        ui.painter().rect_filled(
                                            img_rect,
                                            Rounding::same(4.0),
                                            theme.canvas,
                                        );
                                        reqs.push(i);
                                    }
                                }
                                let name = files
                                    .get(i)
                                    .and_then(|p| p.file_name())
                                    .map(|s| s.to_string_lossy().into_owned())
                                    .unwrap_or_default();
                                let short: String = {
                                    let c: Vec<char> = name.chars().collect();
                                    if c.len() > 11 {
                                        let mut s: String = c[..10].iter().collect();
                                        s.push('…');
                                        s
                                    } else {
                                        name
                                    }
                                };
                                ui.painter().text(
                                    Pos2::new(cell.center().x, cell.bottom() - 11.0),
                                    Align2::CENTER_CENTER,
                                    short,
                                    FontId::proportional(10.0),
                                    if is_cur { theme.accent_text } else { theme.text_dim },
                                );
                                if resp.clicked() {
                                    open_idx = Some(i);
                                }
                            }
                            // 打开画廊 / 键盘移动时把选中项滚到可见位置
                            if need_scroll {
                                let target = Rect::from_min_size(
                                    origin + Vec2::new(sel_now as f32 * step, 0.0),
                                    Vec2::new(cell_w, cell_h),
                                );
                                ui.scroll_to_rect(target, Some(egui::Align::Center));
                            }
                        });
                });
            });

        self.files = files;
        self.thumbs.cache = cache;
        self.thumbs.need_scroll = false;
        if let Some(i) = hover_sel {
            self.thumb_sel = i;
        }
        for i in reqs {
            self.thumbs.request(i);
        }

        // 键盘：Esc 关；←→ 移动选中；Enter 打开选中
        let (esc, enter) = ctx.input(|i| {
            let raw = |key: egui::Key| {
                i.events.iter().any(|e| {
                    matches!(e, egui::Event::Key { key: k, pressed: true, repeat: false, .. } if *k == key)
                })
            };
            (raw(egui::Key::Escape), raw(egui::Key::Enter))
        });
        if esc || close {
            self.show_thumbs = false;
            return;
        }
        let mut sel = self.thumb_sel.min(n - 1);
        let prev_sel = sel;
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
            sel = sel.saturating_sub(1);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
            sel = (sel + 1).min(n - 1);
        }
        self.thumb_sel = sel;
        if sel != prev_sel {
            self.thumbs.need_scroll = true;
            ctx.request_repaint();
        }
        if enter {
            open_idx = Some(sel);
        }
        if let Some(i) = open_idx {
            self.show_thumbs = false;
            self.tab_hold = None;
            self.index = i;
            // 立刻把选中项记到 thumbs 里：open_path 会重置缩略图缓存
            self.thumb_sel = i;
            let p = self.files[i].clone();
            self.open_path(p);
        }
    }

    fn toast(&mut self, ctx: &egui::Context) {
        let Some((msg, t)) = &self.error else { return };
        // 统一提示类 toast 只短暂停留 2 秒，避免长时间遮挡画面/打扰操作。
        if t.elapsed().as_secs_f32() > 2.0 {
            self.error = None;
            return;
        }
        let msg = msg.clone();
        let theme = self.theme;
        egui::Area::new(egui::Id::new("toast"))
            .anchor(Align2::CENTER_TOP, Vec2::new(0.0, TITLE_H + 12.0))
            .order(egui::Order::Tooltip)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(theme.overlay())
                    .stroke(Stroke::new(1.0, theme.border))
                    .rounding(Rounding::same(R_SURF))
                    .inner_margin(egui::Margin::symmetric(14.0, 9.0))
                    .shadow(surface_shadow(&theme))
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new(msg).size(12.0).color(theme.text));
                    });
            });
        ctx.request_repaint();
    }

    // ---------------- 右键菜单 ----------------

    fn ctx_menu_ui(&mut self, ctx: &egui::Context) {
        let Some(menu) = self.ctx_menu else { return };
        if !self.ctx_menu_allowed() {
            self.ctx_menu = None;
            return;
        }
        let theme = self.theme;
        // Esc 关闭（用 key_pressed；菜单里没有输入框，焦点不会抢 Esc）
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.ctx_menu = None;
            return;
        }
        let can_step = self.files.len() > 1;
        let mut act: Option<CtxAct> = None;
        let groups: [&[(CtxAct, &str, bool, bool)]; 7] = [
            &[(CtxAct::Prev, "上一张", can_step, false), (CtxAct::Next, "下一张", can_step, false)],
            &[(CtxAct::Fit, "适应窗口", true, false), (CtxAct::Actual, "实际大小（100%）", true, false)],
            &[
                (CtxAct::RotL, "向左旋转", true, false),
                (CtxAct::RotR, "向右旋转", true, false),
                (CtxAct::FlipH, "水平翻转", true, false),
                (CtxAct::FlipV, "垂直翻转", true, false),
            ],
            &[
                (CtxAct::Crop, "裁切…", true, false),
                (CtxAct::Resize, "调整大小…", true, false),
                (CtxAct::SaveAs, "另存为…", true, false),
            ],
            &[(CtxAct::CopyImg, "复制图片", true, false)],
            &[
                (CtxAct::CopyPath, "复制文件路径", true, false),
                (CtxAct::Reveal, "在资源管理器中显示", true, false),
            ],
            &[(CtxAct::Delete, "删除到回收站", true, true)],
        ];
        let area = egui::Area::new(egui::Id::new("ctx_menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(menu.pos)
            .constrain(true)
            .show(ctx, |ui| {
                surface_frame(&theme, R_MENU)
                    .inner_margin(egui::Margin::same(5.0))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        for (gi, g) in groups.iter().enumerate() {
                            if gi > 0 {
                                ctx_sep(ui, &theme);
                            }
                            for (a, label, en, danger) in g.iter() {
                                if ctx_item(ui, label, *en, *danger, &theme) {
                                    act = Some(*a);
                                }
                            }
                        }
                    });
            });
        let menu_rect = area.response.rect;
        if let Some(a) = act {
            self.ctx_menu = None;
            self.run_ctx_act(a, ctx);
            return;
        }
        // 点菜单外部（任意键按下）关闭
        let outside = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .map(|p| !menu_rect.contains(p))
                    .unwrap_or(false)
        });
        if outside {
            self.ctx_menu = None;
        }
    }

    fn run_ctx_act(&mut self, a: CtxAct, ctx: &egui::Context) {
        match a {
            CtxAct::Prev => self.next(-1),
            CtxAct::Next => self.next(1),
            CtxAct::Fit => self.fit_camera(),
            CtxAct::Actual => self.zoom_to(1.0),
            CtxAct::RotL => self.push_op(Op::RotateCcw),
            CtxAct::RotR => self.push_op(Op::RotateCw),
            CtxAct::FlipH => self.push_op(Op::FlipH),
            CtxAct::FlipV => self.push_op(Op::FlipV),
            CtxAct::Crop => self.enter_crop(),
            CtxAct::Resize => self.open_resize(),
            CtxAct::SaveAs => {
                if self.ensure_base() {
                    self.open_saveas();
                }
            }
            CtxAct::CopyImg => self.copy_image_to_clipboard(),
            CtxAct::CopyPath => {
                if let Some(d) = &self.doc {
                    let p = d.path.display().to_string();
                    ctx.copy_text(p.clone());
                    self.error = Some(("已复制文件路径".into(), Instant::now()));
                }
            }
            CtxAct::Reveal => {
                if let Some(d) = &self.doc {
                    crate::system::reveal_in_explorer(&d.path);
                }
            }
            CtxAct::Delete => {
                if let Some(d) = &self.doc {
                    self.confirm_delete = Some(d.path.clone());
                }
            }
            }
    }

    /// 把当前显示的图（含已做的旋转/翻转/裁切/缩放编辑）以 DIB 写入剪贴板。
    fn copy_image_to_clipboard(&mut self) {
        let Some(doc) = self.doc.clone() else { return };
        let res = if doc.orientation == 1 || (doc.src_w == doc.width && doc.src_h == doc.height)
        {
            crate::system::copy_bgra_as_dib(doc.pixels.as_slice(), doc.width, doc.height)
        } else if self.ensure_base() {
            match self.base.clone() {
                Some((w, h, p)) => crate::system::copy_bgra_as_dib(p.as_slice(), w, h),
                None => return,
            }
        } else {
            return;
        };
        match res {
            Ok(()) => self.error = Some(("已复制图片到剪贴板".into(), Instant::now())),
            Err(e) => self.error = Some((format!("复制图片失败：{e}"), Instant::now())),
        }
    }

    /// 把当前文件移到回收站，然后切到相邻的一张。
    fn delete_current_to_recycle(&mut self) {
        let Some(doc) = self.doc.clone() else { return };
        let path = doc.path.clone();
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        match crate::system::move_to_recycle_bin(&path) {
            Ok(()) => {
                self.pool().clear();
                self.doc = None;
                self.worker = None;
                self.load_rx = None;
                self.reset_edit();
                let mut files = scan_dir(&path);
                files.retain(|f| f != &path);
                self.files = files;
                if self.files.is_empty() {
                    self.index = 0;
                    self.thumb_sel = 0;
                    self.thumbs.reset(&[], self.ui_ctx.clone(), self.settings.plugin_enabled.clone());
                } else {
                    let ni = self.index.min(self.files.len() - 1);
                    self.index = ni;
                    self.thumb_sel = ni;
                    let p = self.files[ni].clone();
                    self.open_path(p);
                }
                self.error = Some((format!("已移到回收站：{name}"), Instant::now()));
            }
            Err(e) => {
                self.error = Some((format!("移到回收站失败：{e}"), Instant::now()));
            }
        }
    }

    /// 删除到回收站的二次确认卡片。
    fn confirm_delete_ui(&mut self, ctx: &egui::Context) {
        let Some(path) = self.confirm_delete.clone() else { return };
        let theme = self.theme;
        let screen = ctx.screen_rect();
        let mut close = false;
        let mut go = false;
        // 遮罩只拦截输入，不关闭弹窗；只能由弹窗自身的「取消」按钮关闭
        egui::Area::new(egui::Id::new("del_scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                ui.allocate_response(screen.size(), Sense::click_and_drag());
                ui.painter().rect_filled(screen, Rounding::ZERO, theme.scrim);
            });
        egui::Area::new(egui::Id::new("del_card"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(theme.overlay())
                    .stroke(Stroke::new(1.0, theme.border))
                    .rounding(Rounding::same(R_SURF))
                    .inner_margin(egui::Margin::symmetric(18.0, 14.0))
                    .shadow(surface_shadow(&theme))
                    .show(ui, |ui| {
                        ui.set_width(400.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("删除到回收站")
                                    .size(14.0)
                                    .strong()
                                    .color(theme.text),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if dialog_close_btn(ui, &theme) {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(8.0);
                        let name = path
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        ui.label(
                            egui::RichText::new(format!(
                                "「{name}」将移到回收站，需要时可以还原。"
                            ))
                            .size(12.0)
                            .color(theme.text),
                        );
                        ui.add_space(12.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if btn_danger(ui, "移到回收站", &theme).clicked() {
                                go = true;
                            }
                            ui.add_space(4.0);
                            if btn_secondary(ui, "取消", &theme).clicked() {
                                close = true;
                            }
                        });
                    });
            });
        if go {
            self.confirm_delete = None;
            self.delete_current_to_recycle();
            return;
        }
        // 确认框只由自身的关闭 / 取消 / 移到回收站按钮关闭，点遮罩或按 Esc 都不关闭
        if close {
            self.confirm_delete = None;
        }
    }

    // ---------------- 实测脚本 ----------------
    fn bench_step(&mut self, ctx: &egui::Context) {
        if self.bench.is_none() {
            return;
        }
        let pool_arc = self.pool.clone();
        // 临时把 bench 取出，便于在本函数里同时调用 self 的其它方法；
        // 除 finish/exit 分支外，末尾一定放回。
        let Some(mut bench) = self.bench.take() else { return };
        // 阶段轨迹 + 卡死看门狗：实测脚本不许把整机挂住
        let key = (bench.stage as u8 as u32) * 100 + self.bench_step as u32;
        if key != self.dbg_key {
            self.dbg_key = key;
            self.dbg_at = Instant::now();
            let doc_name = self
                .doc
                .as_ref()
                .and_then(|d| d.path.file_name().map(|s| s.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "-".into());
            let line = format!(
                "{:>6}ms  stage={:?} step={} doc={} fq={} pool={}MB\n",
                bench.t0.elapsed().as_millis(),
                bench.stage,
                self.bench_step,
                doc_name,
                self.full_quality_at.is_some(),
                pool_arc.lock().map(|p| p.bytes() / (1024 * 1024)).unwrap_or(0),
            );
            let trace = bench.out.with_file_name("trace.txt");
            use std::io::Write as _;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(trace) {
                let _ = f.write_all(line.as_bytes());
            }
        }
        let stalled = self.dbg_at.elapsed().as_secs_f32() > 8.0;
        if stalled {
            // 兜底：任何一步卡住都不要把整机挂住，直接落盘已有数据并退出
            bench
                .m
                .notes
                .push(format!("stalled at {:?} step {}", bench.stage, self.bench_step));
            bench.m.window_inner = format!("{:.0}×{:.0}", self.canvas.width(), self.canvas.height());
            bench.m.texture_pool_bytes = pool_arc.lock().map(|p| p.bytes()).unwrap_or(0);
            let _ = bench.finish();
            std::process::exit(0);
        }
        match bench.stage {
            Stage::WaitFirstFrame => {
                if self.first_frame_done {
                    bench.m.cold_start_to_first_frame_ms = bench.cold_start_ms();
                    bench.stage = Stage::Idle;
                }
                ctx.request_repaint();
            }
            Stage::Idle => {
                // 只在「当前这张确实是本步要测的文件」且瓦片上齐时才记录，
                // 否则切图过程中旧图仍在渲染，会把旧图的数据记到新的一步里。
                let want = self
                    .bench_files
                    .get(self.bench_step.min(1) as usize)
                    .cloned()
                    .unwrap_or_default();
                let info = self.doc.as_ref().filter(|d| d.path == want).map(|d| {
                    (d.width, d.height, d.decode_ms)
                });
                let (Some((w, h, decode_ms)), Some(_)) = (info, self.full_quality_at) else {
                    // 注意：这里必须把 bench 放回，否则实测脚本就断了
                    self.bench = Some(bench);
                    ctx.request_repaint();
                    return;
                };
                let to_full = (self.full_quality_at.unwrap()
                    - self.load_t0.unwrap_or_else(Instant::now))
                .as_secs_f64()
                    * 1000.0;
                let size = format!("{w}×{h}");
                let step = self.bench_step;
                match step {
                    0 => {
                        bench.m.huge_decode_ms = decode_ms;
                        bench.m.huge_to_full_quality_ms = to_full;
                        bench.m.huge_size = size;
                        self.bench_step = 1;
                        if let Some(f) = self.bench_files.get(1).cloned() {
                            self.load_t0 = Some(Instant::now());
                            self.open_path(f);
                        }
                    }
                    1 => {
                        bench.m.big_decode_ms = decode_ms;
                        bench.m.big_to_full_quality_ms = to_full;
                        bench.m.big_size = size;
                        self.bench_step = 2;
                        bench.stage = Stage::Switching;
                        self.switch_t0 = Some(Instant::now());
                        // 回到最大那张，量「切图 + 瓦片上齐」的真实延迟
                        if let Some(f) = self.bench_files.first().cloned() {
                            self.open_path(f);
                        }
                    }
                    _ => {}
                }
                ctx.request_repaint();
            }
            Stage::Switching => {
                let want = self.bench_files.first().cloned().unwrap_or_default();
                let on_target = self.doc.as_ref().map(|d| d.path == want).unwrap_or(false);
                if on_target && self.full_quality_at.is_some() {
                    if let Some(t0) = self.switch_t0 {
                        bench.m.switch_next_ms = t0.elapsed().as_secs_f64() * 1000.0;
                    }
                    self.bench_step = 3;
                    bench.stage = Stage::SwitchSmallA;
                }
                ctx.request_repaint();
            }
            Stage::SwitchSmallA => {
                // 没给到 4 个文件就跳过小图切换这一段
                if self.bench_files.len() < 4 {
                    if let Some(big) = self.bench_files.first().cloned() {
                        self.open_path(big);
                    }
                    bench.stage = Stage::PrePan;
                    self.bench = Some(bench);
                    ctx.request_repaint();
                    return;
                }
                // A 小图只开一次（重复 open 会不停重置加载线程，永远等不到目标）
                if self.bench_step < 4 {
                    self.bench_step = 4;
                    let a = self.bench_files[2].clone();
                    self.open_path(a);
                } else {
                    let a = self.bench_files[2].clone();
                    let on_a = self.doc.as_ref().map(|d| d.path == a).unwrap_or(false);
                    if on_a {
                        let b = self.bench_files[3].clone();
                        self.switch_t0 = Some(Instant::now());
                        self.bench_step = 5;
                        self.open_path(b);
                        bench.stage = Stage::SwitchSmallB;
                    }
                }
                ctx.request_repaint();
            }
            Stage::SwitchSmallB => {
                let b = self.bench_files[3].clone();
                let on_b = self.doc.as_ref().map(|d| d.path == b).unwrap_or(false);
                if self.bench_step == 5 && on_b && self.full_quality_at.is_some() {
                    if let Some(t0) = self.switch_t0 {
                        bench.m.switch_small_ms = t0.elapsed().as_secs_f64() * 1000.0;
                    }
                    self.bench_step = 6;
                    // 平移帧率仍在最大那张上、1:1 下测
                    if let Some(big) = self.bench_files.first().cloned() {
                        self.open_path(big);
                        bench.stage = Stage::PrePan;
                    }
                }
                ctx.request_repaint();
            }
            Stage::PrePan => {
                let want = self.bench_files.first().cloned().unwrap_or_default();
                let on_target = self.doc.as_ref().map(|d| d.path == want).unwrap_or(false);
                if self.bench_step == 6 && on_target && self.full_quality_at.is_some() {
                    self.bench_step = 7;
                    self.zoom_to(1.0);
                    self.pan_last = Instant::now();
                    bench.stage = Stage::Panning;
                }
                ctx.request_repaint();
            }
            Stage::Panning => {
                let now = Instant::now();
                self.pan_frames.push((now - self.pan_last).as_secs_f32() * 1000.0);
                self.pan_last = now;
                self.cam.offset[0] -= 6.0;
                if self.pan_frames.len() >= 123 {
                    let samples: Vec<f32> = self.pan_frames.iter().skip(3).copied().collect();
                    let mean = samples.iter().sum::<f32>() / samples.len() as f32;
                    let mut sorted = samples.clone();
                    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                    // 1% low：取帧间隔的 99 分位（最慢的那些帧）
                    let worst = sorted[((sorted.len() as f32 * 0.99) as usize).min(sorted.len() - 1)];
                    bench.m.pan_frames = samples.len() as u32;
                    bench.m.pan_frame_ms_mean = mean as f64;
                    bench.m.pan_fps_mean = 1000.0 / mean.max(0.001) as f64;
                    bench.m.pan_fps_p1 = 1000.0 / worst.max(0.001) as f64;
                    bench.m.texture_pool_bytes = pool_arc.lock().map(|p| p.bytes()).unwrap_or(0);
                    bench.m.window_inner =
                        format!("{:.0}×{:.0}", self.canvas.width(), self.canvas.height());
                    bench.stage = Stage::Done;
                    let _ = bench.finish();
                    std::process::exit(0);
                }
                ctx.request_repaint();
            }
            Stage::Done => {}
        }
        self.bench = Some(bench);
    }

    /// 第二阶段实测：开图 → 裁切 → 撤销 → Lanczos3 改尺寸（含 Nearest 对照）
    /// → JPEG/PNG 另存 → 上千张目录缩略图首屏与翻页。所有数字都是本机真跑。
    fn bench2_step(&mut self, ctx: &egui::Context) {
        if self.bench2.is_none() {
            return;
        }
        let Some(mut b) = self.bench2.take() else { return };
        let out_dir = b
            .out
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));

        match b.stage {
            Stage2::Open => {
                let want = self.bench2_files.first().cloned().unwrap_or_default();
                let on = self.doc.as_ref().map(|d| d.path == want).unwrap_or(false);
                if on && self.full_quality_at.is_some() {
                    let to_full = (self.full_quality_at.unwrap()
                        - self.load_t0.unwrap_or_else(Instant::now))
                    .as_secs_f64()
                        * 1000.0;
                    b.m.open_to_full_ms = to_full;
                    if let Some(d) = &self.doc {
                        b.m.image = d
                            .path
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        b.m.image_size = format!("{}×{}", d.width, d.height);
                    }
                    // 裁切：从中央切出 60%×60%
                    if self.ensure_base() {
                        let (w, h) = match &self.work {
                            Some(k) => (k.w, k.h),
                            None => (0, 0),
                        };
                        let cw = ((w as f32) * 0.6).round().max(8.0) as u32;
                        let ch = ((h as f32) * 0.6).round().max(8.0) as u32;
                        let cx = (w - cw) / 2;
                        let cy = (h - ch) / 2;
                        let t = Instant::now();
                        self.push_op(Op::Crop { x: cx, y: cy, w: cw, h: ch });
                        b.m.crop_apply_ms = t.elapsed().as_secs_f64() * 1000.0;
                        b.m.crop_result = format!("{cw}×{ch}");
                    }
                    b.stage = Stage2::CropUndo;
                }
                ctx.request_repaint();
            }
            Stage2::Crop | Stage2::CropUndo => {
                let t = Instant::now();
                self.undo_edit();
                b.m.crop_undo_ms = t.elapsed().as_secs_f64() * 1000.0;
                b.stage = Stage2::Resize;
                ctx.request_repaint();
            }
            Stage2::Resize => {
                let (bw, bh) = match &self.base {
                    Some((w, h, _)) => (*w, *h),
                    None => (0, 0),
                };
                if bw == 0 || bh == 0 {
                    b.m.notes.push("无编辑基线，跳过改尺寸".into());
                    b.stage = Stage2::SaveJpeg;
                    ctx.request_repaint();
                    self.bench2 = Some(b);
                    return;
                }
                let scale = 4000.0 / bw.max(bh) as f32;
                let tw = ((bw as f32 * scale).round() as u32).max(1);
                let th = ((bh as f32 * scale).round() as u32).max(1);
                let t = Instant::now();
                self.push_op(Op::Resize {
                    w: tw,
                    h: th,
                    filter: Filter::Lanczos3,
                });
                b.m.resize_lanczos_ms = t.elapsed().as_secs_f64() * 1000.0;
                b.m.resize_result = format!("{tw}×{th}");
                // Nearest 对照：只量纯核耗时，不影响当前编辑状态
                if let Some((bw, bh, base)) = self.base.clone() {
                    let t = Instant::now();
                    let _ = edit::replay(
                        bw,
                        bh,
                        &base,
                        &[Op::Resize {
                            w: tw,
                            h: th,
                            filter: Filter::Nearest,
                        }],
                    );
                    b.m.resize_nearest_ms = t.elapsed().as_secs_f64() * 1000.0;
                }
                b.stage = Stage2::SaveJpeg;
                ctx.request_repaint();
            }
            Stage2::SaveJpeg | Stage2::SavePng => {
                let Some(work) = self.work.clone() else {
                    b.m.notes.push("无工作图像，跳过另存".into());
                    b.stage = Stage2::Done;
                    ctx.request_repaint();
                    self.bench2 = Some(b);
                    return;
                };
                let src = self.doc.as_ref().map(|d| d.path.clone());
                let jpeg = b.stage == Stage2::SaveJpeg;
                let p = out_dir.join(if jpeg { "stage2_work.jpg" } else { "stage2_work.png" });
                let _ = std::fs::remove_file(&p);
                let opts = SaveOpts {
                    quality: 90,
                    keep_exif: true,
                    keep_icc: true,
                    allow_overwrite: true,
                    src: src.as_deref(),
                };
                let t = Instant::now();
                match encode::write_image(&p, work.w, work.h, &work.pixels, &opts) {
                    Ok(()) => {
                        let ms = t.elapsed().as_secs_f64() * 1000.0;
                        let bytes = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                        if jpeg {
                            b.m.save_jpeg_ms = ms;
                            b.m.save_jpeg_bytes = bytes;
                        } else {
                            b.m.save_png_ms = ms;
                            b.m.save_png_bytes = bytes;
                        }
                    }
                    Err(e) => b
                        .m
                        .notes
                        .push(format!("{} 另存失败: {e}", if jpeg { "JPEG" } else { "PNG" })),
                }
                b.stage = if jpeg { Stage2::SavePng } else { Stage2::ThumbsOpen };
                ctx.request_repaint();
            }
            Stage2::ThumbsOpen => {
                // 造一个上千张的小图目录（同一张 480×300 复制），测「列出 + 首屏」
                let dir = out_dir.join("many");
                let _ = std::fs::create_dir_all(&dir);
                let t0 = Instant::now();
                let seed = dir.join("seed.jpg");
                if !seed.exists() {
                    let (w, h) = (480u32, 300u32);
                    let mut px = vec![0u8; (w * h * 4) as usize];
                    for y in 0..h {
                        for x in 0..w {
                            let i = ((y * w + x) * 4) as usize;
                            px[i] = (x * 255 / w) as u8;
                            px[i + 1] = (y * 255 / h) as u8;
                            px[i + 2] = 160;
                            px[i + 3] = 255;
                        }
                    }
                    let opts = SaveOpts {
                        quality: 85,
                        keep_exif: false,
                        keep_icc: false,
                        allow_overwrite: true,
                        src: None,
                    };
                    let _ = encode::write_image(&seed, w, h, &px, &opts);
                }
                let want = 1200usize;
                for n in 0..want {
                    let p = dir.join(format!("img_{n:04}.jpg"));
                    if !p.exists() {
                        let _ = std::fs::copy(&seed, &p);
                    }
                }
                let prep_ms = t0.elapsed().as_secs_f64() * 1000.0;
                let mut list: Vec<PathBuf> = std::fs::read_dir(&dir)
                    .map(|rd| {
                        rd.filter_map(|e| e.ok().map(|e| e.path()))
                            .filter(|p| {
                                p.extension()
                                    .map(|e| e.eq_ignore_ascii_case("jpg"))
                                    .unwrap_or(false)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                list.sort();
                b.m.thumbs_files = list.len() as u32;
                b.m.notes
                    .push(format!("缩略图测试目录准备耗时 {prep_ms:.0} ms（含造 {} 张）", list.len()));
                if list.is_empty() {
                    b.stage = Stage2::Done;
                    ctx.request_repaint();
                    self.bench2 = Some(b);
                    return;
                }
                self.files = list;
                self.index = 0;
                self.open_path(self.files[0].clone());
                self.show_thumbs = true;
                self.thumb_sel = 0;
                self.start_thumbs(ctx);
                for i in 0..12.min(self.files.len()) {
                    self.thumbs.request(i);
                }
                b.mark = Instant::now();
                b.stage = Stage2::ThumbsFirst;
                ctx.request_repaint();
            }
            Stage2::ThumbsFirst => {
                let need = 12.min(self.files.len());
                if self.thumbs.count() >= need || b.mark.elapsed().as_secs_f32() > 6.0 {
                    b.m.thumbs_first_screen_ms = b.mark.elapsed().as_secs_f64() * 1000.0;
                    b.m.thumbs_first_screen_count = self.thumbs.count() as u32;
                    b.mark = Instant::now();
                    for i in need..(need + 32).min(self.files.len()) {
                        self.thumbs.request(i);
                    }
                    b.stage = Stage2::ThumbsScroll;
                }
                ctx.request_repaint();
            }
            Stage2::ThumbsScroll => {
                let need = (12 + 32).min(self.files.len());
                if self.thumbs.count() >= need || b.mark.elapsed().as_secs_f32() > 6.0 {
                    b.m.thumbs_scroll_page_ms = b.mark.elapsed().as_secs_f64() * 1000.0;
                    b.m.thumbs_decoded_total = self.thumbs.decoded_total;
                    b.m.window_inner =
                        format!("{:.0}×{:.0}", self.canvas.width(), self.canvas.height());
                    b.m.notes.push(format!(
                        "缩略图目录 {} 张，全程只解码 {} 张（虚拟化按需解码）",
                        b.m.thumbs_files, b.m.thumbs_decoded_total
                    ));
                    b.stage = Stage2::Done;
                }
                ctx.request_repaint();
            }
            Stage2::Done => {
                let _ = b.finish();
                crate::log_line("bench2 done");
                std::process::exit(0);
            }
        }
        self.bench2 = Some(b);
    }

    fn shot_step(&mut self, ctx: &egui::Context) {
        let Some(dir) = self.shot_dir.clone() else { return };
        let now = Instant::now();

        if self.shot_pending {
            if let Some(img) = take_screenshot(ctx) {
                let name = match self.shot_step {
                    0 => "shot1_dark.png",
                    1 => "shot2_light.png",
                    2 => "shot3_thumbs.png",
                    _ => "shot4_settings.png",
                };
                let _ = std::fs::create_dir_all(&dir);
                let _ = save_color_image(&dir.join(name), &img);
                self.shot_pending = false;
                self.shot_step += 1;
                self.shot_at = Some(now);
            } else {
                ctx.request_repaint();
                return;
            }
        }

        match self.shot_step {
            0..=3 => {
                if !self.shot_armed {
                    // 先把本步要呈现的界面状态设好，等它渲染稳定后再截图
                    match self.shot_step {
                        0 => {}
                        1 => {
                            self.settings.theme_str = "light".into();
                            self.theme = Theme::of_glass(ThemeMode::Light, self.glass_theme_on());
                            self.theme.apply(ctx);
                            if self.glass_theme_on() {
                                let _ = crate::glass::apply(crate::wndhook::hwnd(), true, true);
                            }
                        }
                        2 => {
                            self.settings.theme_str = "dark".into();
                            self.theme = Theme::of_glass(ThemeMode::Dark, self.glass_theme_on());
                            self.theme.apply(ctx);
                            if self.glass_theme_on() {
                                let _ = crate::glass::apply(crate::wndhook::hwnd(), true, false);
                            }
                            self.show_thumbs = true;
                            self.start_thumbs(ctx);
                        }
                        _ => {
                            self.show_thumbs = false;
                            self.show_settings = true;
                            self.settings_cat = self.shot_cat.unwrap_or(1).min(5);
                        }
                    }
                    self.shot_armed = true;
                    self.shot_at = Some(now);
                    ctx.request_repaint();
                    return;
                }
                let need: u128 = match self.shot_step {
                    2 => 1800,
                    _ => 700,
                };
                let waited = now
                    .duration_since(self.shot_at.unwrap_or(now))
                    .as_millis();
                let thumbs_ready = self.shot_step != 2 || self.thumbs.count() >= 4;
                if waited < need || !thumbs_ready {
                    ctx.request_repaint();
                    return;
                }
                self.shot_armed = false;
                self.shot_pending = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
                self.shot_at = Some(now);
                ctx.request_repaint();
            }
            _ => {
                if now.duration_since(self.shot_at.unwrap_or(now)).as_millis() > 400 {
                    self.release_current_doc();
                    std::process::exit(0);
                }
                ctx.request_repaint();
            }
        }
    }

    /// `--mem` 自检：按顺序打开 mem.files 里的每张图，就绪并稳定后采样；
    /// 全部跑完落盘 JSON 并退出。
    fn mem_step(&mut self, ctx: &egui::Context) {
        crate::memprobe::timer_stage();
        let Some(mut m) = self.mem.take() else { return };
        if m.finished {
            self.mem = Some(m);
            return;
        }
        // 自检期间持续驱动重绘（否则空闲时 update 不再被调用，采样就停住了）
        ctx.request_repaint_after(crate::memprobe::wait_hint());

        if m.files.is_empty() {
            // 空窗口基线模式：跑满 6.5s（覆盖 t+1s / t+3s / t+6s 三个点）后退出
            if m.wall0.elapsed() >= std::time::Duration::from_millis(6500) {
                self.mem_finish(&mut m, ctx);
                return;
            }
            self.mem = Some(m);
            return;
        }
        if m.step >= m.files.len() {
            self.mem_finish(&mut m, ctx);
            return;
        }
        let target = m.files[m.step].clone();
        let ready = match &self.doc {
            Some(d) => {
                d.path == target
                    && self.load_rx.is_none()
                    && self.worker.as_ref().map(|w| w.inflight_count() == 0).unwrap_or(true)
            }
            None => false,
        };
        if ready {
            if m.ready_ms.is_none() {
                m.ready_ms = Some(m.entered.elapsed().as_millis() as u64);
            }
            let waited = m.entered.elapsed().as_millis() as u64;
            if waited >= m.ready_ms.unwrap_or(0) + m.settle_ms {
                let pool = self.pool();
                let detail = format!(
                    "pool={:.1}MB/{}块 doc={:.1}MB{} files={}",
                    pool.bytes() as f64 / 1048576.0,
                    pool.len(),
                    self.doc.as_ref().map(|d| d.pixels.len() as f64 / 1048576.0).unwrap_or(0.0),
                    self.doc.as_ref().map(|d| if d.pixels.is_mapped() { "(mapped)" } else { "" }).unwrap_or(""),
                    self.files.len()
                );
                drop(pool);
                let label = format!(
                    "{}#{} open:{}",
                    if m.step == 0 { "首张" } else { "切到" },
                    m.step + 1,
                    crate::memprobe::file_short(&target)
                );
                m.samples.push(crate::memprobe::sample(&label, Some(detail), &m.wall0, &m.entered));
                m.step += 1;
                if m.step >= m.files.len() {
                    self.mem_finish(&mut m, ctx);
                    return;
                }
                m.entered = Instant::now();
                m.ready_ms = None;
                let next = m.files[m.step].clone();
                self.open_path(next);
            }
        } else if self.load_rx.is_none()
            && self.doc.as_ref().map(|d| d.path != target).unwrap_or(true)
            && m.entered.elapsed().as_millis() >= 500
        {
            // 预算拦截/解码失败不会产生新 doc，记一条失败采样后继续下一张，避免自检卡死。
            let label = format!(
                "失败#{} open:{}",
                m.step + 1,
                crate::memprobe::file_short(&target)
            );
            m.samples.push(crate::memprobe::sample(
                &label,
                Some("未打开（超限、资源不足或解码失败）".into()),
                &m.wall0,
                &m.entered,
            ));
            m.step += 1;
            if m.step >= m.files.len() {
                self.mem_finish(&mut m, ctx);
                return;
            }
            m.entered = Instant::now();
            m.ready_ms = None;
            let next = m.files[m.step].clone();
            self.open_path(next);
        }
        self.mem = Some(m);
    }

    fn mem_finish(&mut self, m: &mut crate::memprobe::MemRun, _ctx: &egui::Context) {
        if !m.finished {
            m.notes.push(format!(
                "总共 {} 步，墙钟 {:.1}s",
                m.samples.len(),
                m.wall0.elapsed().as_secs_f64()
            ));
            m.notes.push("采样点=doc 就绪且瓦片生成线程无在途任务后，再等 1500ms".into());
            crate::memprobe::write_report(m, &[]);
            m.finished = true;
        }
        // process::exit 不跑 Drop，先显式释放映射文件，避免自检结束留下大图缓存。
        self.release_current_doc();
        std::process::exit(0);
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame_no += 1;
        self.latency_tick();
        // 帧间隔采样（仅排查用：环境变量 PICVIEWER_FRAME_LOG=1 时每 60 帧写一行日志）
        if frame_log_on() {
            let now = Instant::now();
            if let Some(prev) = self.perf_last {
                let dt = prev.elapsed().as_secs_f64() * 1000.0;
                if dt < 2000.0 {
                    self.perf_dts.push(dt);
                }
            }
            self.perf_last = Some(now);
            if self.perf_dts.len() >= 60 {
                let mut v = std::mem::take(&mut self.perf_dts);
                v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let n = v.len();
                let avg = v.iter().sum::<f64>() / n as f64;
                let win = ctx.screen_rect().size();
                let (tiles, inflight) = match &self.worker {
                    Some(w) => {
                        let p = self.pool.lock().unwrap_or_else(|e| e.into_inner());
                        (p.len(), w.inflight_count())
                    }
                    None => (0, 0),
                };
                crate::log_line(&format!(
                    "FRAMES n={} avg={:.1} p50={:.1} p95={:.1} max={:.1} win={:.0}x{:.0} tiles={} inflight={}",
                    n,
                    avg,
                    v[n / 2],
                    v[(n as f32 * 0.95) as usize % n],
                    v[n - 1],
                    win.x,
                    win.y,
                    tiles,
                    inflight
                ));
            }
        }
        // 跟踪窗口尺寸变化：记录「正在缩放」时刻，供瓦片请求节流使用
        let wsz = ctx.screen_rect().size();
        let win_size_changed =
            (wsz.x - self.win_size[0]).abs() > 0.5 || (wsz.y - self.win_size[1]).abs() > 0.5;
        if win_size_changed {
            self.win_size = [wsz.x, wsz.y];
            self.resize_t = Some(Instant::now());
        }
        self.window_size_tick(ctx, win_size_changed);
        if self.frame_no == 1 {
            crate::memprobe::stage("第 1 帧 update");
        } else if self.frame_no == 2 {
            crate::memprobe::stage("第 1 帧渲染完成");
        }
        self.ui_ctx = Some(ctx.clone());
        // 自检用：把一条 Tab 键事件塞进本帧原始事件队列，走和真实按键完全相同的处理分支
        if self.doc.is_some()
            && !self.show_thumbs
            && crate::INJECT_TAB.load(std::sync::atomic::Ordering::Relaxed)
        {
            ctx.input_mut(|i| {
                i.events.push(egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
            });
            crate::INJECT_TAB.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        // 自检注入（--tab-hold / --drop-sim）必须在 tab_keys 之前，走与真实输入相同的事件路径
        crate::selfcheck_step(ctx, self.doc.is_some(), self.frame_no);
        // 全屏按 Esc 退出并恢复窗口与 UI（弹窗 / 菜单 / 画廊打开时 Esc 先归它们，不退出全屏）
        if self.fullscreen_esc_allowed() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.set_fullscreen(ctx, false);
        }
        // 缩略图画廊快捷键：按住 Tab 显示、松开隐藏，点按 Tab / Space 开关；须在 canvas_ui 之前
        self.tab_keys(ctx);
        if self.thumbs.pump(ctx) {
            ctx.request_repaint();
        }
        self.poll_system_theme(ctx);
        self.update_tick(ctx);
        self.title_bar(ctx);
        // 上报原生命中参数：标题栏高度、可拖动区右边界（排除按钮组）、全屏时禁用
        crate::wndhook::set_layout(
            ctx.pixels_per_point(),
            self.title_drag_right,
            TITLE_H,
            !self.fullscreen,
        );
        self.canvas_ui(ctx);
        self.edge_nav(ctx);
        self.toolbar(ctx);
        self.ctx_menu_ui(ctx);
        self.thumbs_overlay(ctx);
        self.resize_dialog(ctx);
        self.saveas_dialog(ctx);
        self.confirm_delete_ui(ctx);
        self.settings_window(ctx);
        self.wizard_ui(ctx);
        self.toast(ctx);
        self.bench_step(ctx);
        self.bench2_step(ctx);
        self.shot_step(ctx);
        self.mem_step(ctx);
        self.first_frame_done = true;
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.glass_on && self.theme.glass {
            // 玻璃生效：最底层用半透明基调色，透出 DWM 模糊背景；各面板 / 画布再用半透明
            // 主题色叠加，保证文字对比度。
            // 注意：透明表面交给 DWM 时按 sRGB 码值做预乘混合，这里必须用「未预乘颜色 × alpha」。
            // 不能直接用 Color32 内部的线性预乘 gamma 字节：浅色基底会被抬得过高，叠加后过曝发白。
            let [sr, sg, sb, sa] = self.theme.glass_base.to_srgba_unmultiplied();
            let a = sa as f32 / 255.0;
            return [sr as f32 * a / 255.0, sg as f32 * a / 255.0, sb as f32 * a / 255.0, a];
        }
        let c = self.theme.bg;
        [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, 1.0]
    }

    fn on_exit(&mut self) {
        self.save_window_size_on_exit();
    }
}

// ---------------- 辅助 ----------------

/// 裁切框最小边长（图像像素）
const CROP_MIN: f32 = 8.0;

/// 裁切手柄对应的鼠标光标。
fn crop_handle_cursor(hd: Handle) -> egui::CursorIcon {
    match hd {
        Handle::Nw | Handle::Se => egui::CursorIcon::ResizeNwSe,
        Handle::Ne | Handle::Sw => egui::CursorIcon::ResizeNeSw,
        Handle::N | Handle::S => egui::CursorIcon::ResizeVertical,
        Handle::E | Handle::W => egui::CursorIcon::ResizeHorizontal,
        Handle::Move => egui::CursorIcon::Grab,
    }
}

/// 框外拉出新框：锚点（已夹到图像内）固定，终点跟随指针；整框限制在图像内、可选锁定比例、不小于 CROP_MIN。
fn crop_new_rect(
    anchor: (f32, f32),
    cur: (f32, f32),
    ratio: Option<f32>,
    iw: f32,
    ih: f32,
) -> (f32, f32, f32, f32) {
    let (ax, ay) = anchor;
    let cx = cur.0.clamp(0.0, iw);
    let cy = cur.1.clamp(0.0, ih);
    let right = cx >= ax;
    let down = cy >= ay;
    let max_w = (if right { iw - ax } else { ax }).max(1.0);
    let max_h = (if down { ih - ay } else { ay }).max(1.0);
    let mut w = (cx - ax).abs();
    let mut h = (cy - ay).abs();
    if let Some(r) = ratio {
        let r = r.max(1e-6);
        if w / r >= h {
            h = w / r;
        } else {
            w = h * r;
        }
        if w > max_w {
            w = max_w;
            h = w / r;
        }
        if h > max_h {
            h = max_h;
            w = h * r;
        }
        let mw = CROP_MIN.min(max_w);
        let mh = CROP_MIN.min(max_h);
        if w < mw {
            w = mw;
            h = w / r;
        }
        if h < mh {
            h = mh;
            w = h * r;
        }
        if w > max_w {
            w = max_w;
            h = w / r;
        }
        if h > max_h {
            h = max_h;
            w = h * r;
        }
    } else {
        w = w.clamp(CROP_MIN.min(max_w), max_w);
        h = h.clamp(CROP_MIN.min(max_h), max_h);
    }
    let x = if right { ax } else { ax - w };
    let y = if down { ay } else { ay - h };
    (
        x.clamp(0.0, (iw - w).max(0.0)),
        y.clamp(0.0, (ih - h).max(0.0)),
        w,
        h,
    )
}

/// 拖动手柄后的裁切框：对边固定不被挪动、移动边夹在 [0, 图像尺寸] 内且与对边至少隔 CROP_MIN；
/// 锁定比例时以对边（N/S 边手柄为对边 + 水平中心，E/W 同理）为锚点等比缩放，越界则整体缩小而不是移位。
fn crop_resize_rect(
    start: (f32, f32, f32, f32),
    hd: Handle,
    dx: f32,
    dy: f32,
    ratio: Option<f32>,
    iw: f32,
    ih: f32,
) -> (f32, f32, f32, f32) {
    let (sx, sy, sw, sh) = start;
    let (x0, y0, x1, y1) = (sx, sy, sx + sw, sy + sh);
    let west = matches!(hd, Handle::W | Handle::Nw | Handle::Sw);
    let east = matches!(hd, Handle::E | Handle::Ne | Handle::Se);
    let north = matches!(hd, Handle::N | Handle::Nw | Handle::Ne);
    let south = matches!(hd, Handle::S | Handle::Se | Handle::Sw);
    if let Some(r) = ratio {
        let r = r.max(1e-6);
        let ax = if west {
            x1
        } else if east {
            x0
        } else {
            (x0 + x1) * 0.5
        };
        let ay = if north {
            y1
        } else if south {
            y0
        } else {
            (y0 + y1) * 0.5
        };
        let max_w = if west {
            ax
        } else if east {
            iw - ax
        } else {
            2.0 * ax.min(iw - ax)
        }
        .max(1.0);
        let max_h = if north {
            ay
        } else if south {
            ih - ay
        } else {
            2.0 * ay.min(ih - ay)
        }
        .max(1.0);
        let cx = (x0 + x1) * 0.5 + dx;
        let cy = (y0 + y1) * 0.5 + dy;
        let want_w = (cx - ax).abs();
        let want_h = (cy - ay).abs();
        let mut w = match (west || east, north || south) {
            (true, true) => want_w.max(want_h * r),
            (true, false) => want_w,
            (false, true) => want_h * r,
            (false, false) => sw,
        }
        .max(1.0);
        let mut h = w / r;
        if w > max_w {
            w = max_w;
            h = w / r;
        }
        if h > max_h {
            h = max_h;
            w = h * r;
        }
        if w < CROP_MIN.min(max_w) {
            w = CROP_MIN.min(max_w);
            h = w / r;
        }
        if h < CROP_MIN.min(max_h) {
            h = CROP_MIN.min(max_h);
            w = h * r;
        }
        if w > max_w {
            w = max_w;
            h = w / r;
        }
        if h > max_h {
            h = max_h;
            w = h * r;
        }
        let nx = if west {
            ax - w
        } else if east {
            ax
        } else {
            (ax - w * 0.5).clamp(0.0, (iw - w).max(0.0))
        };
        let ny = if north {
            ay - h
        } else if south {
            ay
        } else {
            (ay - h * 0.5).clamp(0.0, (ih - h).max(0.0))
        };
        return (
            nx.clamp(0.0, (iw - w).max(0.0)),
            ny.clamp(0.0, (ih - h).max(0.0)),
            w,
            h,
        );
    }
    // 自由比例：只移动被拖的那条边（或两条），对边原地不动
    let min_w = CROP_MIN.min(sw);
    let min_h = CROP_MIN.min(sh);
    let mut nx0 = x0;
    let mut nx1 = x1;
    let mut ny0 = y0;
    let mut ny1 = y1;
    if west {
        nx0 = (x0 + dx).min(x1 - min_w).max(0.0);
    }
    if east {
        nx1 = (x1 + dx).max(x0 + min_w).min(iw);
    }
    if north {
        ny0 = (y0 + dy).min(y1 - min_h).max(0.0);
    }
    if south {
        ny1 = (y1 + dy).max(y0 + min_h).min(ih);
    }
    (nx0, ny0, (nx1 - nx0).max(1.0), (ny1 - ny0).max(1.0))
}

fn take_screenshot(ctx: &egui::Context) -> Option<egui::ColorImage> {
    ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::Screenshot { image, .. } => Some((**image).clone()),
            _ => None,
        })
    })
}

fn save_color_image(path: &std::path::Path, img: &egui::ColorImage) -> Result<(), String> {
    let (w, h) = (img.size[0] as u32, img.size[1] as u32);
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for px in &img.pixels {
        let a = px.to_array();
        bgra.extend_from_slice(&[a[2], a[1], a[0], a[3]]);
    }
    crate::encode::save_bgra(path, w, h, &bgra)
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for path in [
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\simhei.ttf",
        "C:\\Windows\\Fonts\\simsun.ttc",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert("cjk".to_owned(), egui::FontData::from_owned(bytes));
            if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                f.insert(0, "cjk".to_owned());
            }
            if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                f.push("cjk".to_owned());
            }
            break;
        }
    }
    ctx.set_fonts(fonts);
}

pub fn scan_dir(p: &std::path::Path) -> Vec<PathBuf> {
    let dir = p.parent().unwrap_or(std::path::Path::new("."));
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|q| {
                    q.is_file()
                        && q.extension()
                            .and_then(|e| e.to_str())
                            .map(|e| decode::caps_for(e).map(|c| c.read).unwrap_or(false))
                            .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn human_size(b: u64) -> String {
    let b = b as f64;
    if b >= 1024.0 * 1024.0 {
        format!("{:.1} MB", b / (1024.0 * 1024.0))
    } else if b >= 1024.0 {
        format!("{:.0} KB", b / 1024.0)
    } else {
        format!("{b:.0} B")
    }
}

fn cat_shortcuts(ui: &mut egui::Ui, theme: &Theme) {
    set_section_label(ui, theme, "查看与切换");
    set_card(ui, theme, |ui| {
        for (i, (k, v)) in [
            ("← / →", "上一张 / 下一张（在当前目录内循环）"),
            ("PageUp / PageDown", "上一张 / 下一张（同 ← / →）"),
            ("Home / End", "首张 / 末张"),
            ("Tab", "缩略图画廊（按住显示 / 点按开关）"),
            ("空格", "缩略图画廊开关（备用键）"),
            ("滚轮", "以光标为中心缩放"),
            ("拖动", "平移"),
            ("双击", "适应窗口"),
            ("0", "适应窗口"),
            ("1", "100%"),
        ]
        .iter()
        .enumerate()
        {
            if i > 0 {
                set_divider(ui, theme);
            }
            key_row(ui, theme, k, v);
        }
    });
    set_section_label(ui, theme, "文件与编辑");
    set_card(ui, theme, |ui| {
        for (i, (k, v)) in [
            ("Ctrl+O", "打开图片…"),
            ("Ctrl+Z", "撤销编辑"),
            ("Ctrl+Shift+Z", "重做编辑"),
            ("Ctrl+C", "复制当前图片到剪贴板"),
            ("Del", "删除当前图片（二次确认）"),
        ]
        .iter()
        .enumerate()
        {
            if i > 0 {
                set_divider(ui, theme);
            }
            key_row(ui, theme, k, v);
        }
    });
}

// ---------------- 设置页自绘控件（全部走 Theme token，深浅主题共用一套） ----------------

/// 小节标题：卡片上方一行小字。
fn set_section_label(ui: &mut egui::Ui, theme: &Theme, text: &str) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 16.0), Sense::hover());
    ui.painter().text(
        Pos2::new(r.left() + 2.0, r.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(11.0),
        theme.text_dim,
    );
    ui.add_space(6.0);
}

/// 分组卡片：`card` 底 + 淡边框 + 圆角 10 + 统一内边距，内容铺满整宽。
fn set_card(ui: &mut egui::Ui, theme: &Theme, add: impl FnOnce(&mut egui::Ui)) {
    let w = ui.available_width();
    egui::Frame::none()
        .fill(theme.card)
        .stroke(Stroke::new(1.0, theme.card_border))
        .rounding(Rounding::same(10.0))
        .inner_margin(egui::Margin { left: 16.0, right: 16.0, top: 10.0, bottom: 10.0 })
        .show(ui, |ui| {
            ui.set_width((w - 32.0).max(40.0));
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);
            add(ui);
        });
    ui.add_space(16.0);
}

/// 卡片内部分隔线（整宽 1px）。
fn set_divider(ui: &mut egui::Ui, theme: &Theme) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 9.0), Sense::hover());
    ui.painter().rect_filled(
        Rect::from_min_size(Pos2::new(r.left(), r.center().y), Vec2::new(w, 1.0)),
        Rounding::ZERO,
        theme.card_border,
    );
}

/// 提示文字（11px 次要色，自动换行）。
fn set_hint(ui: &mut egui::Ui, theme: &Theme, text: &str) {
    ui.label(egui::RichText::new(text).size(11.0).color(theme.text_dim));
}

/// 数值显示：整数不带小数点，带小数的保留 1 位。
fn fmt_num(v: f32) -> String {
    if (v - v.round()).abs() < 0.05 {
        format!("{:.0}", v.round())
    } else {
        format!("{:.1}", v)
    }
}

/// 自绘水平滑块核心：4px 轨道 + 强调色填充 + 圆形滑块（悬停/拖动放大并加光晕）+ 键盘可点轨道跳转。
/// 返回是否有数值变化。`width` 为整行宽度，高度固定 24。
fn slider_core(
    ui: &mut egui::Ui,
    theme: &Theme,
    width: f32,
    value: &mut f32,
    min: f32,
    max: f32,
    step: f32,
) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::click_and_drag());
    let hot = resp.hovered() || resp.dragged();
    if hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let pad = 9.0;
    let x0 = r.left() + pad;
    let x1 = r.right() - pad;
    let mut changed = false;
    if resp.dragged() || resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            let t = ((p.x - x0) / (x1 - x0)).clamp(0.0, 1.0);
            let raw = min + (max - min) * t;
            let snapped = if step > 0.0 {
                min + ((raw - min) / step).round() * step
            } else {
                raw
            };
            let v = snapped.clamp(min, max);
            if (v - *value).abs() > 1e-4 {
                *value = v;
                changed = true;
            }
        }
    }
    let t = ((*value - min) / (max - min).max(1e-6)).clamp(0.0, 1.0);
    let cy = r.center().y;
    let track = Rect::from_min_max(Pos2::new(x0, cy - 2.0), Pos2::new(x1, cy + 2.0));
    ui.painter().rect_filled(track, Rounding::same(2.0), theme.control);
    let kx = x0 + (x1 - x0) * t;
    if kx > x0 + 0.5 {
        ui.painter().rect_filled(
            Rect::from_min_max(track.min, Pos2::new(kx, track.max.y)),
            Rounding::same(2.0),
            theme.accent,
        );
    }
    let kr = if hot { 8.0 } else { 7.0 };
    if hot {
        let halo = theme.accent.gamma_multiply(0.22);
        ui.painter().circle_filled(Pos2::new(kx, cy), kr + 5.0, halo);
    }
    ui.painter().circle_filled(Pos2::new(kx, cy), kr, theme.knob);
    ui.painter().circle_stroke(Pos2::new(kx, cy), kr, Stroke::new(2.0, theme.accent));
    changed
}

/// 设置页滑块行：左侧标题 + 右侧数值 + 下方整宽轨道。
fn set_slider_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    title: &str,
    value: &mut f32,
    min: f32,
    max: f32,
    step: f32,
    unit: &str,
) -> bool {
    let w = ui.available_width();
    let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::hover());
    ui.painter().text(
        Pos2::new(hr.left() + 1.0, hr.center().y),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(13.0),
        theme.text,
    );
    let vtxt = format!("{}{}", fmt_num(*value), unit);
    ui.painter().text(
        Pos2::new(hr.right() - 1.0, hr.center().y),
        Align2::RIGHT_CENTER,
        vtxt,
        FontId::proportional(12.5),
        theme.accent_text,
    );
    ui.add_space(2.0);
    slider_core(ui, theme, w, value, min, max, step)
}

/// 自绘开关（胶囊轨道 + 圆形旋钮）：开 = 强调底、旋钮靠右；关 = 控件底色 + 描边、旋钮靠左。
fn draw_switch(p: &egui::Painter, theme: &Theme, r: Rect, on: bool, hot: bool) {
    let rad = r.height() * 0.5;
    let track = if on {
        if hot {
            mix_color(theme.accent_fill, Color32::WHITE, 0.10)
        } else {
            theme.accent_fill
        }
    } else if hot {
        mix_color(theme.control, theme.text_dim, 0.22)
    } else {
        theme.control
    };
    p.rect_filled(r, Rounding::same(rad), track);
    if !on {
        p.rect_stroke(r, Rounding::same(rad), Stroke::new(1.0, theme.card_border));
    }
    let kr = rad - 3.0;
    let cy = r.center().y;
    let cx = if on { r.right() - kr - 3.0 } else { r.left() + kr + 3.0 };
    p.circle_filled(Pos2::new(cx, cy), kr, theme.knob);
}

/// 设置页开关行：左侧标题 + 说明，右侧 40×22 开关，整行可点。
fn set_toggle_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    title: &str,
    sub: &str,
    on: &mut bool,
    enabled: bool,
) -> bool {
    let w = ui.available_width();
    let h = if sub.is_empty() { 40.0 } else { 50.0 };
    let (r, resp) = ui.allocate_exact_size(
        Vec2::new(w, h),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let ty = if sub.is_empty() { r.center().y } else { r.center().y - 9.0 };
    ui.painter().text(
        Pos2::new(r.left() + 1.0, ty),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(13.0),
        if enabled { theme.text } else { theme.text_dim },
    );
    if !sub.is_empty() {
        ui.painter().with_clip_rect(Rect::from_min_max(r.min, Pos2::new(r.right() - 52.0, r.max.y))).text(
            Pos2::new(r.left() + 1.0, r.center().y + 9.0),
            Align2::LEFT_CENTER,
            sub,
            FontId::proportional(11.0),
            theme.text_dim,
        );
    }
    let sw = Rect::from_min_size(Pos2::new(r.right() - 42.0, r.center().y - 11.0), Vec2::new(40.0, 22.0));
    draw_switch(ui.painter(), theme, sw, if enabled { *on } else { false }, enabled && resp.hovered());
    if enabled && resp.clicked() {
        *on = !*on;
        true
    } else {
        false
    }
}

/// 分段选择器（三选一）：圆角槽 + 选中段强调底白字。返回本次点中的段下标。
fn set_segmented(ui: &mut egui::Ui, theme: &Theme, labels: &[&str], sel: usize) -> Option<usize> {
    let w = ui.available_width();
    let (full, _) = ui.allocate_exact_size(Vec2::new(w, 36.0), Sense::hover());
    ui.painter().rect_filled(full, Rounding::same(9.0), theme.bg);
    ui.painter().rect_stroke(full, Rounding::same(9.0), Stroke::new(1.0, theme.card_border));
    let inner = full.shrink(3.0);
    let n = labels.len().max(1);
    let sw = inner.width() / n as f32;
    let mut clicked = None;
    for (i, l) in labels.iter().enumerate() {
        let seg = Rect::from_min_size(
            Pos2::new(inner.left() + sw * i as f32, inner.top()),
            Vec2::new(sw, inner.height()),
        );
        let resp = ui.interact(seg, ui.id().with(("seg", i)), Sense::click());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if i == sel {
            ui.painter().rect_filled(seg, Rounding::same(7.0), theme.accent_fill);
            ui.painter().text(
                seg.center(),
                Align2::CENTER_CENTER,
                *l,
                FontId::proportional(12.5),
                theme.on_accent,
            );
        } else {
            let fg = if resp.hovered() { theme.text } else { theme.text_dim };
            ui.painter().text(seg.center(), Align2::CENTER_CENTER, *l, FontId::proportional(12.5), fg);
        }
        if resp.clicked() {
            clicked = Some(i);
        }
    }
    clicked
}

/// 快捷键行：左侧键帽（圆角小胶囊 + 等宽字）+ 右侧说明。
fn key_row(ui: &mut egui::Ui, theme: &Theme, key: &str, desc: &str) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 32.0), Sense::hover());
    let galley = ui.fonts(|f| f.layout_no_wrap(key.to_owned(), FontId::monospace(11.0), theme.text));
    let kw = (galley.size().x + 16.0).max(30.0).min(164.0);
    let pill = Rect::from_min_size(Pos2::new(r.left() + 1.0, r.center().y - 10.0), Vec2::new(kw, 20.0));
    ui.painter().rect_filled(pill, Rounding::same(5.0), theme.hover);
    ui.painter().rect_stroke(pill, Rounding::same(5.0), Stroke::new(1.0, theme.card_border));
    ui.painter().galley(
        Pos2::new(pill.center().x - galley.size().x * 0.5, pill.center().y - galley.size().y * 0.5),
        galley,
        theme.text,
    );
    ui.painter().with_clip_rect(Rect::from_min_max(Pos2::new(r.left() + 172.0, r.min.y), r.max)).text(
        Pos2::new(r.left() + 172.0, r.center().y),
        Align2::LEFT_CENTER,
        desc,
        FontId::proportional(12.5),
        theme.text,
    );
}

/// 设置页左侧分类小图标（16px 栅格手绘：滑块 / 链接 / 外观 / 插件 / 键盘 / 关于）。
fn paint_set_nav_icon(p: &egui::Painter, c: Pos2, idx: usize, color: Color32) {
    let s = Stroke::new(1.4, color);
    match idx {
        0 => {
            for (dy, kx) in [(-4.5f32, -2.5f32), (0.0, 3.0), (4.5, -3.5)] {
                p.line_segment(
                    [Pos2::new(c.x - 6.0, c.y + dy), Pos2::new(c.x + 6.0, c.y + dy)],
                    Stroke::new(1.2, color.gamma_multiply(0.75)),
                );
                p.circle_filled(Pos2::new(c.x + kx, c.y + dy), 2.0, color);
            }
        }
        1 => {
            let l = Rect::from_min_size(Pos2::new(c.x - 6.5, c.y - 2.8), Vec2::new(8.5, 5.6));
            let r = Rect::from_min_size(Pos2::new(c.x - 2.0, c.y - 2.8), Vec2::new(8.5, 5.6));
            p.rect_stroke(l, Rounding::same(2.8), s);
            p.rect_stroke(r, Rounding::same(2.8), s);
        }
        2 => {
            p.circle_stroke(c, 2.6, s);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::TAU / 8.0;
                let d = Vec2::new(a.cos(), a.sin());
                p.line_segment([c + d * 4.4, c + d * 6.0], s);
            }
        }
        3 => {
            p.line_segment([Pos2::new(c.x - 2.2, c.y - 6.0), Pos2::new(c.x - 2.2, c.y - 3.4)], s);
            p.line_segment([Pos2::new(c.x + 2.2, c.y - 6.0), Pos2::new(c.x + 2.2, c.y - 3.4)], s);
            p.rect_stroke(
                Rect::from_min_size(Pos2::new(c.x - 4.2, c.y - 3.4), Vec2::new(8.4, 6.4)),
                Rounding::same(2.0),
                s,
            );
            p.line_segment([Pos2::new(c.x, c.y + 3.0), Pos2::new(c.x, c.y + 6.0)], s);
        }
        4 => {
            let b = Rect::from_min_size(Pos2::new(c.x - 6.5, c.y - 4.2), Vec2::new(13.0, 8.4));
            p.rect_stroke(b, Rounding::same(2.0), s);
            p.line_segment(
                [Pos2::new(c.x - 3.0, c.y + 1.4), Pos2::new(c.x + 3.0, c.y + 1.4)],
                Stroke::new(1.2, color),
            );
            for kx in [-3.2f32, 0.0, 3.2] {
                p.circle_filled(Pos2::new(c.x + kx, c.y - 1.4), 0.8, color);
            }
        }
        _ => {
            // 关于：信息圆圈 + i
            p.circle_stroke(c, 6.0, s);
            p.circle_filled(Pos2::new(c.x, c.y - 2.6), 1.0, color);
            p.line_segment(
                [Pos2::new(c.x, c.y - 0.2), Pos2::new(c.x, c.y + 3.2)],
                Stroke::new(1.5, color),
            );
        }
    }
}

/// 「外观」页的迷你界面预览：用当前主题 token 画一个小窗口（标题栏 + 画布 + 图片 + 浮动工具条）。
fn paint_theme_preview(ui: &mut egui::Ui, theme: &Theme) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 118.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, Rounding::same(8.0), theme.bg);
    p.rect_stroke(r, Rounding::same(8.0), Stroke::new(1.0, theme.card_border));
    // 标题栏
    let tb = Rect::from_min_size(r.min + Vec2::new(1.0, 1.0), Vec2::new(r.width() - 2.0, 21.0));
    p.rect_filled(
        tb,
        Rounding { nw: 7.0, ne: 7.0, sw: 0.0, se: 0.0 },
        theme.bar,
    );
    p.line_segment(
        [Pos2::new(tb.left(), tb.bottom()), Pos2::new(tb.right(), tb.bottom())],
        Stroke::new(1.0, theme.border),
    );
    p.circle_filled(Pos2::new(tb.left() + 14.0, tb.center().y), 4.0, theme.accent);
    p.rect_filled(
        Rect::from_min_size(Pos2::new(tb.left() + 25.0, tb.center().y - 2.5), Vec2::new(86.0, 5.0)),
        Rounding::same(2.5),
        theme.text_dim.gamma_multiply(0.75),
    );
    for k in 0..4usize {
        let x = tb.right() - 15.0 - k as f32 * 19.0;
        p.circle_filled(Pos2::new(x, tb.center().y), 2.4, theme.text_dim);
    }
    // 画布
    let canvas = Rect::from_min_max(
        Pos2::new(r.left() + 1.0, tb.bottom() + 1.0),
        Pos2::new(r.right() - 1.0, r.bottom() - 1.0),
    );
    p.rect_filled(
        canvas,
        Rounding { nw: 0.0, ne: 0.0, sw: 7.0, se: 7.0 },
        theme.canvas,
    );
    // 图片占位（带投影与三块配色）
    let img = Rect::from_center_size(
        Pos2::new(canvas.center().x, canvas.center().y - 4.0),
        Vec2::new((canvas.width() * 0.42).min(220.0), 50.0),
    );
    p.rect_filled(img.translate(Vec2::new(0.0, 2.0)), Rounding::same(4.0), theme.img_shadow.gamma_multiply(0.35));
    p.rect_filled(img, Rounding::same(4.0), theme.bar);
    p.rect_stroke(img, Rounding::same(4.0), Stroke::new(1.0, theme.img_line));
    let inr = img.shrink(6.0);
    p.rect_filled(
        Rect::from_min_max(inr.min, Pos2::new(inr.left() + inr.width() * 0.42, inr.bottom())),
        Rounding::same(3.0),
        theme.accent,
    );
    p.rect_filled(
        Rect::from_min_max(
            Pos2::new(inr.left() + inr.width() * 0.46, inr.top()),
            Pos2::new(inr.right(), inr.top() + inr.height() * 0.46),
        ),
        Rounding::same(3.0),
        mix_color(theme.accent, theme.bar, 0.42),
    );
    p.rect_filled(
        Rect::from_min_max(
            Pos2::new(inr.left() + inr.width() * 0.46, inr.top() + inr.height() * 0.54),
            inr.max,
        ),
        Rounding::same(3.0),
        mix_color(theme.accent, theme.bar, 0.70),
    );
    // 浮动工具条
    let bar = Rect::from_center_size(
        Pos2::new(canvas.center().x, r.bottom() - 17.0),
        Vec2::new(148.0, 22.0),
    );
    p.rect_filled(bar.translate(Vec2::new(0.0, 2.0)), Rounding::same(11.0), theme.shadow.gamma_multiply(0.55));
    p.rect_filled(bar, Rounding::same(11.0), theme.bar);
    p.rect_stroke(bar, Rounding::same(11.0), Stroke::new(1.0, theme.border));
    for k in 0..5usize {
        let x = bar.left() + 18.0 + k as f32 * 28.0;
        if k == 2 {
            p.circle_filled(Pos2::new(x, bar.center().y), 4.6, theme.accent_soft);
            p.circle_filled(Pos2::new(x, bar.center().y), 2.6, theme.accent);
        } else {
            p.circle_filled(Pos2::new(x, bar.center().y), 2.6, theme.text_dim);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tri {
    Off,
    On,
    Mixed,
}

/// 自绘方形复选框（支持三态）：16px 圆角方框 + 对勾 / 半选横线 + 右侧标签，整行可点。
fn check_square(ui: &mut egui::Ui, st: Tri, label: &str, theme: &Theme) -> egui::Response {
    let font = FontId::proportional(12.5);
    let galley = ui.fonts(|f| f.layout_no_wrap(label.to_string(), font.clone(), theme.text));
    let w = 30.0 + galley.size().x;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let box_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 2.0, rect.center().y - 8.0),
        Vec2::splat(16.0),
    );
    let rr = Rounding::same(4.0);
    match st {
        Tri::On => {
            let fill = if resp.hovered() {
                mix_color(theme.accent_fill, Color32::WHITE, 0.10)
            } else {
                theme.accent_fill
            };
            ui.painter().rect_filled(box_rect, rr, fill);
            let c = box_rect.center();
            let s = Stroke::new(2.0, theme.on_accent);
            ui.painter().line_segment([Pos2::new(c.x - 3.6, c.y + 0.2), Pos2::new(c.x - 1.0, c.y + 2.8)], s);
            ui.painter().line_segment([Pos2::new(c.x - 1.0, c.y + 2.8), Pos2::new(c.x + 3.8, c.y - 2.6)], s);
        }
        Tri::Mixed => {
            ui.painter().rect_filled(box_rect, rr, theme.accent_soft);
            let bd = if resp.hovered() { theme.accent } else { theme.accent_fill };
            ui.painter().rect_stroke(box_rect, rr, Stroke::new(1.0, bd));
            let c = box_rect.center();
            ui.painter().line_segment(
                [Pos2::new(c.x - 3.6, c.y), Pos2::new(c.x + 3.6, c.y)],
                Stroke::new(2.0, theme.accent_text),
            );
        }
        Tri::Off => {
            let bd = if resp.hovered() { theme.accent } else { theme.control };
            ui.painter().rect_filled(box_rect, rr, theme.bar);
            ui.painter().rect_stroke(box_rect, rr, Stroke::new(1.5, bd));
        }
    }
    ui.painter().galley(
        Pos2::new(box_rect.right() + 10.0, rect.center().y - galley.size().y * 0.5),
        galley,
        theme.text,
    );
    resp
}

fn paint_app_icon(p: &egui::Painter, r: Rect, theme: &Theme) {
    p.rect_filled(r, Rounding::same(4.0), theme.accent);
    let inner = r.shrink(3.0);
    p.rect_filled(inner, Rounding::same(2.0), theme.bar);
    p.circle_filled(inner.center() - Vec2::new(1.0, 1.0), 1.8, theme.accent);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WinGlyph {
    Min,
    Max,
    Close,
}

/// 窗口按钮一律手绘矢量图形：不依赖字体里的 ✕/□ 字形，缩放与字体替换都不会变成豆腐块。
fn win_btn(ui: &mut egui::Ui, glyph: WinGlyph, theme: &Theme, danger: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(44.0, TITLE_H), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(
            r,
            Rounding::ZERO,
            if danger { theme.danger } else { theme.hover },
        );
    }
    let color = if resp.hovered() && danger { theme.on_accent } else { theme.text_dim };
    let c = r.center();
    let st = Stroke::new(1.2, color);
    let h = 5.0;
    match glyph {
        WinGlyph::Min => {
            ui.painter()
                .line_segment([Pos2::new(c.x - h, c.y), Pos2::new(c.x + h, c.y)], st);
        }
        WinGlyph::Max => {
            let box_rect = Rect::from_center_size(c, Vec2::splat(h * 2.0));
            ui.painter().rect_stroke(box_rect, Rounding::same(1.0), st);
        }
        WinGlyph::Close => {
            ui.painter().line_segment(
                [Pos2::new(c.x - h, c.y - h), Pos2::new(c.x + h, c.y + h)],
                st,
            );
            ui.painter().line_segment(
                [Pos2::new(c.x + h, c.y - h), Pos2::new(c.x - h, c.y + h)],
                st,
            );
        }
    }
    resp
}

fn tool_button(ui: &mut egui::Ui, it: &ToolItem, theme: &Theme, show_label: bool) -> egui::Response {
    let w = if show_label { 46.0 } else { 34.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, BAR_H - 14.0), Sense::click());
    let hovered = resp.hovered() && it.enabled;
    if hovered {
        ui.painter().rect_filled(rect, Rounding::same(8.0), theme.hover);
    }
    let fg = if it.enabled { theme.text } else { theme.text_dim.gamma_multiply(0.45) };
    let icon_center = if show_label {
        Pos2::new(rect.center().x, rect.top() + 14.0)
    } else {
        rect.center()
    };
    paint_icon(ui.painter(), icon_center, it.icon, fg);
    if show_label {
        ui.painter().text(
            Pos2::new(rect.center().x, rect.bottom() - 8.0),
            Align2::CENTER_CENTER,
            it.label,
            FontId::proportional(9.0),
            if it.enabled { theme.text_dim } else { theme.text_dim.gamma_multiply(0.45) },
        );
    }
    resp.on_hover_text(it.hint)
}

fn paint_icon(p: &egui::Painter, c: Pos2, icon: Icon, color: Color32) {
    let s = Stroke::new(1.4, color);
    let r = Rect::from_center_size(c, Vec2::splat(13.0));
    match icon {
        Icon::Grid => {
            let h = 5.0;
            p.rect_stroke(
                Rect::from_min_size(c - Vec2::splat(5.0), Vec2::splat(h)),
                Rounding::same(1.0),
                s,
            );
            p.rect_stroke(
                Rect::from_min_size(Pos2::new(c.x + 0.5, c.y - 5.0), Vec2::splat(h)),
                Rounding::same(1.0),
                s,
            );
            p.rect_stroke(
                Rect::from_min_size(Pos2::new(c.x - 5.0, c.y + 0.5), Vec2::splat(h)),
                Rounding::same(1.0),
                s,
            );
            p.rect_stroke(
                Rect::from_min_size(Pos2::new(c.x + 0.5, c.y + 0.5), Vec2::splat(h)),
                Rounding::same(1.0),
                s,
            );
        }
        Icon::Fit => {
            p.rect_stroke(r.shrink(1.0), Rounding::same(2.0), s);
            p.line_segment(
                [r.left_top() + Vec2::new(1.5, 4.5), r.left_top() + Vec2::new(4.5, 4.5)],
                s,
            );
            p.line_segment(
                [r.left_top() + Vec2::new(4.5, 1.5), r.left_top() + Vec2::new(4.5, 4.5)],
                s,
            );
        }
        Icon::Ratio => {
            p.text(c, Align2::CENTER_CENTER, "1:1", FontId::proportional(9.5), color);
        }
        Icon::Rotate => {
            p.circle_stroke(c, 4.6, s);
            let tip = Pos2::new(c.x + 4.6, c.y - 4.0);
            p.line_segment([tip, tip + Vec2::new(-3.2, 0.0)], s);
            p.line_segment([tip, tip + Vec2::new(0.0, 3.2)], s);
        }
        Icon::RotateCcw => {
            p.circle_stroke(c, 4.6, s);
            let tip = Pos2::new(c.x - 4.6, c.y - 4.0);
            p.line_segment([tip, tip + Vec2::new(3.2, 0.0)], s);
            p.line_segment([tip, tip + Vec2::new(0.0, 3.2)], s);
        }
        Icon::FlipV => {
            p.line_segment(
                [Pos2::new(c.x - 5.0, c.y), Pos2::new(c.x + 5.0, c.y)],
                Stroke::new(1.0, color.gamma_multiply(0.7)),
            );
            p.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - 5.0, c.y - 2.0),
                    Pos2::new(c.x - 5.0, c.y - 6.0),
                    Pos2::new(c.x - 1.0, c.y - 6.0),
                ],
                color,
                Stroke::NONE,
            ));
            p.rect_stroke(
                Rect::from_min_size(Pos2::new(c.x - 5.0, c.y + 1.0), Vec2::splat(5.0)),
                Rounding::same(1.0),
                s,
            );
        }
        Icon::Reset => {
            p.circle_stroke(c, 4.6, s);
            p.line_segment(
                [Pos2::new(c.x - 2.4, c.y - 1.2), Pos2::new(c.x, c.y)],
                s,
            );
            p.line_segment(
                [Pos2::new(c.x, c.y), Pos2::new(c.x, c.y - 3.0)],
                s,
            );
        }
        Icon::Flip => {
            p.line_segment(
                [Pos2::new(c.x, c.y - 5.0), Pos2::new(c.x, c.y + 5.0)],
                Stroke::new(1.0, color.gamma_multiply(0.7)),
            );
            p.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - 2.0, c.y - 5.0),
                    Pos2::new(c.x - 6.0, c.y - 5.0),
                    Pos2::new(c.x - 6.0, c.y - 1.0),
                ],
                color,
                Stroke::NONE,
            ));
            p.rect_stroke(
                Rect::from_min_size(Pos2::new(c.x + 1.0, c.y - 5.0), Vec2::splat(5.0)),
                Rounding::same(1.0),
                s,
            );
        }
        Icon::Crop => {
            p.line_segment([Pos2::new(c.x - 4.0, c.y - 6.0), Pos2::new(c.x - 4.0, c.y + 4.0)], s);
            p.line_segment([Pos2::new(c.x - 6.0, c.y - 4.0), Pos2::new(c.x + 4.0, c.y - 4.0)], s);
            p.line_segment([Pos2::new(c.x + 4.0, c.y - 4.0), Pos2::new(c.x + 4.0, c.y + 6.0)], s);
            p.line_segment([Pos2::new(c.x - 4.0, c.y + 4.0), Pos2::new(c.x + 6.0, c.y + 4.0)], s);
        }
        Icon::Resize => {
            p.rect_stroke(r.shrink(2.0), Rounding::same(1.0), s);
            p.line_segment([Pos2::new(c.x - 2.0, c.y + 2.0), Pos2::new(c.x + 3.0, c.y - 3.0)], s);
            p.line_segment([Pos2::new(c.x + 3.0, c.y - 3.0), Pos2::new(c.x + 0.5, c.y - 3.0)], s);
            p.line_segment([Pos2::new(c.x + 3.0, c.y - 3.0), Pos2::new(c.x + 3.0, c.y - 0.5)], s);
        }
        Icon::SaveAs => {
            p.rect_stroke(r.shrink(2.0), Rounding::same(1.0), s);
            p.line_segment([Pos2::new(c.x, c.y - 4.0), Pos2::new(c.x, c.y + 2.0)], s);
            p.line_segment([Pos2::new(c.x - 2.5, c.y - 1.5), Pos2::new(c.x, c.y - 4.0)], s);
            p.line_segment([Pos2::new(c.x + 2.5, c.y - 1.5), Pos2::new(c.x, c.y - 4.0)], s);
        }
        Icon::Play => {
            p.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - 3.5, c.y - 5.0),
                    Pos2::new(c.x + 5.0, c.y),
                    Pos2::new(c.x - 3.5, c.y + 5.0),
                ],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Prev => {
            let s = Stroke::new(1.6, color);
            p.line_segment([Pos2::new(c.x + 2.2, c.y - 4.6), Pos2::new(c.x - 2.4, c.y)], s);
            p.line_segment([Pos2::new(c.x - 2.4, c.y), Pos2::new(c.x + 2.2, c.y + 4.6)], s);
        }
        Icon::Next => {
            let s = Stroke::new(1.6, color);
            p.line_segment([Pos2::new(c.x - 2.2, c.y - 4.6), Pos2::new(c.x + 2.4, c.y)], s);
            p.line_segment([Pos2::new(c.x + 2.4, c.y), Pos2::new(c.x - 2.2, c.y + 4.6)], s);
        }
        Icon::Gear => {
            p.circle_stroke(c, 4.2, s);
            p.circle_filled(c, 1.4, color);
            for k in 0..6 {
                let a = k as f32 * std::f32::consts::TAU / 6.0;
                let d = Vec2::new(a.cos(), a.sin());
                p.line_segment([c + d * 4.2, c + d * 6.0], s);
            }
        }
    }
}

/// 把内嵌的各档 RGBA 图标做成 egui 贴图（标题栏 / 设置页 / 引导卡片共用）。
fn make_icon_textures(ctx: &egui::Context) -> Vec<(u32, egui::TextureHandle)> {
    ICON_RGBA
        .iter()
        .map(|(size, bytes)| {
            let img =
                egui::ColorImage::from_rgba_unmultiplied([*size as usize, *size as usize], bytes);
            let h =
                ctx.load_texture(format!("app_icon_{size}"), img, egui::TextureOptions::LINEAR);
            (*size, h)
        })
        .collect()
}

/// 透明棋盘格：只在图像显示区域内铺，格子 16 物理像素、不随缩放变，格点锚在图像左上角。
/// 缩放节流窗口（毫秒）：窗口尺寸停止变化这么久之后才补齐新瓦片。
/// 默认 160；排查时可用 `PICVIEWER_RESIZE_DEBOUNCE_MS` 覆盖（0 = 关闭节流）。
fn resize_debounce_ms() -> u64 {
    static MS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MS.get_or_init(|| {
        std::env::var("PICVIEWER_RESIZE_DEBOUNCE_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(160)
    })
}

/// 是否开启帧间隔日志（`PICVIEWER_FRAME_LOG=1`）。
fn frame_log_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("PICVIEWER_FRAME_LOG").map(|v| v == "1").unwrap_or(false))
}

fn paint_checker(
    painter: &egui::Painter,
    canvas: Rect,
    disp: Rect,
    ppp: f32,
    col_a: Color32,
    col_b: Color32,
) {
    let view = disp.intersect(canvas);
    if view.width() <= 0.0 || view.height() <= 0.0 {
        return;
    }
    let p = painter.with_clip_rect(canvas);
    p.rect_filled(view, Rounding::ZERO, col_a);
    let ppp = ppp.max(0.5);
    const CELL_PX: i64 = 16;
    let ax = (disp.left() * ppp).round() as i64;
    let ay = (disp.top() * ppp).round() as i64;
    let vx0 = (view.left() * ppp).floor() as i64;
    let vy0 = (view.top() * ppp).floor() as i64;
    let vx1 = (view.right() * ppp).ceil() as i64;
    let vy1 = (view.bottom() * ppp).ceil() as i64;
    let ix0 = (vx0 - ax).div_euclid(CELL_PX);
    let ix1 = (vx1 - ax - 1).div_euclid(CELL_PX);
    let iy0 = (vy0 - ay).div_euclid(CELL_PX);
    let iy1 = (vy1 - ay - 1).div_euclid(CELL_PX);
    let mut mesh = egui::Mesh::default();
    let inv = 1.0 / ppp;
    for iy in iy0..=iy1 {
        for ix in ix0..=ix1 {
            // (0,0) 与底色同为 A 档，只画另一档
            if (ix + iy).rem_euclid(2) == 0 {
                continue;
            }
            let x0 = (ax + ix * CELL_PX).max(vx0);
            let x1 = (ax + (ix + 1) * CELL_PX).min(vx1);
            let y0 = (ay + iy * CELL_PX).max(vy0);
            let y1 = (ay + (iy + 1) * CELL_PX).min(vy1);
            if x1 > x0 && y1 > y0 {
                mesh.add_colored_rect(
                    Rect::from_min_max(
                        Pos2::new(x0 as f32 * inv, y0 as f32 * inv),
                        Pos2::new(x1 as f32 * inv, y1 as f32 * inv),
                    ),
                    col_b,
                );
            }
        }
    }
    if !mesh.is_empty() {
        p.add(egui::Shape::mesh(mesh));
    }
}

/// 图片边界：由内向外「1 物理像素细边线 + 5 层递减透明度的柔和投影」，
/// 取代原来的硬线 + 单层黑晕；线宽与扩散半径都按物理像素换算，不随缩放变粗。
/// 放大溢出画布时被画布剪裁，只保留仍落在画布内的部分。
fn paint_image_border(painter: &egui::Painter, canvas: Rect, disp: Rect, ppp: f32, theme: &Theme) {
    let ppp = ppp.max(0.5);
    let snap = |v: f32| (v * ppp).round() / ppp;
    let w = 1.0 / ppp;
    let l = snap(disp.left());
    let r = snap(disp.right());
    let t = snap(disp.top());
    let b = snap(disp.bottom());
    if r <= l || b <= t {
        return;
    }
    // 可见范围（离画布四边至少 1px 的边才画投影）
    let vis_rect = Rect::from_min_max(Pos2::new(l, t), Pos2::new(r, b));
    if !vis_rect.intersects(canvas) {
        return;
    }
    let p = painter.with_clip_rect(canvas);
    let shadow = theme.img_shadow;
    const LAYERS: usize = 5;
    let a0 = shadow.a() as f32;
    // 由外向内叠 5 圈：外圈最淡、内圈最浓，形成自然的柔和扩散
    for i in (0..LAYERS).rev() {
        let grow = w * (1.0 + i as f32 * 1.35);
        let fall = 1.0 - (i as f32 + 0.5) / (LAYERS as f32);
        let alpha = (a0 * fall * fall * 0.85).round().clamp(0.0, 255.0) as u8;
        if alpha == 0 {
            continue;
        }
        let col = Color32::from_rgba_unmultiplied(shadow.r(), shadow.g(), shadow.b(), alpha);
        p.rect_stroke(
            vis_rect.expand(grow),
            Rounding::ZERO,
            Stroke::new(w * 1.35, col),
        );
    }
    // 最内层：紧贴图像外沿的 1 物理像素细线，保证边界清晰但不生硬
    let line = Color32::from_rgba_unmultiplied(
        theme.img_line.r(),
        theme.img_line.g(),
        theme.img_line.b(),
        235,
    );
    p.rect_stroke(vis_rect.expand(w * 0.5), Rounding::ZERO, Stroke::new(w, line));
}

/// 右键菜单一项：整行可点，悬停高亮；不可用项置灰且不响应。高度 / 圆角 / 字号与统一组件规范一致。
fn ctx_item(ui: &mut egui::Ui, label: &str, enabled: bool, danger: bool, theme: &Theme) -> bool {
    let want = Vec2::new(CTX_W, CTX_ITEM_H);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(want, sense);
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().rect_filled(rect, Rounding::same(R_ITEM), theme.hover);
    }
    let fg = if !enabled {
        theme.text_dim.gamma_multiply(0.5)
    } else if danger {
        theme.danger_text
    } else {
        theme.text
    };
    ui.painter().text(
        Pos2::new(rect.left() + 12.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.5),
        fg,
    );
    enabled && resp.clicked()
}

/// 右键菜单分组之间的分隔线。
fn ctx_sep(ui: &mut egui::Ui, theme: &Theme) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(CTX_W, 9.0), Sense::hover());
    let y = r.center().y - 0.5;
    ui.painter().rect_filled(
        Rect::from_min_max(Pos2::new(r.left() + 10.0, y), Pos2::new(r.right() - 10.0, y + 1.0)),
        Rounding::ZERO,
        theme.border,
    );
}












#[cfg(test)]
mod phase6_tests {
    use super::default_save_fmt;
    use crate::encode::WRITE_EXTS;

    #[test]
    fn saveas_default_format_follows_original() {
        let ext_of = |ext: &str| WRITE_EXTS[default_save_fmt(ext)];
        assert_eq!(ext_of("png"), "png");
        assert_eq!(ext_of("jpg"), "jpg");
        assert_eq!(ext_of("jpeg"), "jpg");
        assert_eq!(ext_of("JPEG"), "jpg");
        assert_eq!(ext_of("jfif"), "jpg");
        assert_eq!(ext_of("webp"), "webp");
        assert_eq!(ext_of("bmp"), "bmp");
        assert_eq!(ext_of("tif"), "tif");
        assert_eq!(ext_of("tiff"), "tif");
        assert_eq!(ext_of("gif"), "gif");
        assert_eq!(ext_of("ico"), "ico");
        // 原格式不支持保存（HEIC / RAW / SVG 等）时回退 PNG
        assert_eq!(ext_of("svg"), "png");
        assert_eq!(ext_of("heic"), "png");
        assert_eq!(ext_of("cr2"), "png");
        assert_eq!(ext_of(""), "png");
    }
}
