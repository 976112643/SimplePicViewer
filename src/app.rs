//! 主界面（第一阶段）。
//!
//! 最终界面规范见 docs/UI_LAYOUT.md：
//! - 顶部 32px 自绘标题栏：图标 + 文件名（编辑时前面加模式名）+ 三个窗口按钮，不放功能；
//! - 功能全部在「图片下方、水平居中、宽度自适应」的浮动工具条里（圆角 12 / 柔和阴影）；
//! - 工具条正下方居中一行只读状态文字；
//! - 纯画布，无常驻缩略图；Tab 唤出模态缩略图浮层；
//! - 深/浅两套主题，颜色只从 `Theme` 取。
//!
//! 依赖版本固定在 eframe/egui 0.29 + wgpu 22（见 Cargo.toml），因此这里的 API 以该版本为准。

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Rounding, Sense, Stroke, Vec2,
};
use eframe::egui_wgpu;

use crate::bench::{Bench, Stage};
use crate::decode::{self, Decoded};
use crate::plugins::PluginHost;
use crate::render::{self, Camera, RenderRes, TilePool, TilesCallback};
use crate::settings::Settings;
use crate::theme::{Theme, ThemeMode};
use crate::tiler::{Doc, TileKey, TileWorker};

const TITLE_H: f32 = 32.0;
const BAR_H: f32 = 52.0;
const STATUS_H: f32 = 18.0;
const BOTTOM_H: f32 = 52.0;

pub struct Args {
    pub open: Option<PathBuf>,
    pub bench_out: Option<PathBuf>,
    pub bench_files: Vec<PathBuf>,
    pub shot_dir: Option<PathBuf>,
}

enum LoadMsg {
    Ok(Box<(PathBuf, Decoded)>),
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
    Settings,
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
    Flip,
    Crop,
    Resize,
    SaveAs,
    Play,
    Gear,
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
    full_quality_at: Option<Instant>,

    show_settings: bool,
    settings_cat: usize,
    wizard: Option<usize>,
    show_thumbs: bool,
    thumb_sel: usize,
    thumbs: Vec<Option<egui::TextureHandle>>,
    thumb_rx: Option<Receiver<(usize, u32, u32, Vec<u8>)>>,

    error: Option<(String, Instant)>,
    canvas: Rect,
    first_frame_done: bool,

    bench: Option<Bench>,
    bench_files: Vec<PathBuf>,
    bench_step: u8,
    pan_frames: Vec<f32>,
    pan_last: Instant,
    switch_t0: Option<Instant>,

    shot_dir: Option<PathBuf>,
    shot_step: u8,
    shot_at: Option<Instant>,
    dbg_key: u32,
    dbg_at: Instant,
    shot_pending: bool,
    shot_armed: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, args: Args) -> Self {
        setup_fonts(&cc.egui_ctx);
        let settings = Settings::load();
        let theme = Theme::of(ThemeMode::parse(&settings.theme_str));
        theme.apply(&cc.egui_ctx);

        let host = PluginHost::load_all(|id, d| settings.plugin_on(id, d));
        let rs = cc
            .wgpu_render_state
            .clone()
            .expect("需要 wgpu 后端（eframe 的 wgpu feature）");
        let pool_obj = TilePool::new(&rs.device, rs.target_format, settings.cache_mb);
        let bgl = pool_obj.bgl();
        let res = RenderRes::new(&rs, bgl);
        rs.renderer.write().callback_resources.insert(res);
        let pool: render::SharedPool = Arc::new(Mutex::new(pool_obj));

        let mut bench = None;
        let mut open = args.open.clone();
        if let Some(out) = args.bench_out.clone() {
            bench = Some(Bench::new(out));
            if let Some(f) = args.bench_files.first() {
                open = Some(f.clone());
            }
        }
        let mut files = Vec::new();
        let mut index = 0usize;
        if let Some(p) = &open {
            files = scan_dir(p);
            index = files.iter().position(|f| f == p).unwrap_or(0);
        }
        let wizard = if settings.first_run_done { None } else { Some(0) };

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
            full_quality_at: None,
            show_settings: false,
            settings_cat: 0,
            wizard,
            show_thumbs: false,
            thumb_sel: 0,
            thumbs: Vec::new(),
            thumb_rx: None,
            error: None,
            canvas: Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0)),
            first_frame_done: false,
            bench,
            bench_files: args.bench_files,
            bench_step: 0,
            pan_frames: Vec::new(),
            pan_last: Instant::now(),
            switch_t0: None,
            shot_dir: args.shot_dir,
            shot_step: 0,
            shot_at: None,
            dbg_key: 0,
            dbg_at: Instant::now(),
            shot_pending: false,
            shot_armed: false,
        };
        if app.shot_dir.is_some() {
            // 截图模式不弹首次引导，保证画面干净
            app.wizard = None;
            // 起始计时给上，否则 shot_step 的「等 500ms」永远不成立
            app.shot_at = Some(Instant::now());
        }
        if let Some(p) = open {
            app.open_path(p);
        }
        app
    }

    fn pool(&self) -> MutexGuard<'_, TilePool> {
        self.pool.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn open_path(&mut self, path: PathBuf) {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        if let Some(p) = self.plugins.decoder_for_ext(&ext) {
            let t0 = Instant::now();
            if let Ok((w, h, bgra)) = p.decode(&path) {
                let dec = Decoded {
                    src_w: w,
                    src_h: h,
                    orientation: 1,
                    pixels: bgra,
                    decode_ms: t0.elapsed().as_secs_f64() * 1000.0,
                };
                let id = p.manifest.id.clone();
                self.install_doc(path, dec, Some(id));
                return;
            }
        }
        let (tx, rx) = channel::<LoadMsg>();
        let p = path.clone();
        std::thread::Builder::new()
            .name("wic-decode".into())
            .spawn(move || {
                let msg = match decode::decode_wic(&p) {
                    Ok(d) => LoadMsg::Ok(Box::new((p, d))),
                    Err(e) => LoadMsg::Err(e),
                };
                let _ = tx.send(msg);
            })
            .ok();
        self.load_rx = Some(rx);
        self.load_t0 = Some(Instant::now());
        self.files = scan_dir(&path);
        self.index = self.files.iter().position(|f| f == &path).unwrap_or(0);
        self.full_quality_at = None;
        self.thumbs.clear();
        self.thumbs = vec![None; self.files.len()];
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
            return;
        }
        let file_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let (dw, dh) = Doc::display_dims(dec.src_w, dec.src_h, dec.orientation);
        let doc = Arc::new(Doc {
            path,
            src_w: dec.src_w,
            src_h: dec.src_h,
            orientation: dec.orientation,
            width: dw,
            height: dh,
            pixels: Arc::new(dec.pixels),
            decode_ms: dec.decode_ms,
            file_bytes,
            from_plugin: plugin,
        });
        self.pool().clear();
        self.cam = Camera::fit(dw, dh, self.fit_area());
        self.worker = Some(TileWorker::new(doc.clone()));
        self.doc = Some(doc);
        self.load_rx = None;
        self.full_quality_at = None;
    }

    fn fit_area(&self) -> [f32; 2] {
        let w = (self.canvas.width() - 32.0).max(64.0);
        let h = (self.canvas.height() - BAR_H - STATUS_H - 44.0).max(64.0);
        [w, h]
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

    fn status_text(&self) -> String {
        match &self.doc {
            None => "没有打开图片".into(),
            Some(d) => format!(
                "{}×{} · {} · {:.0}% · {}/{}",
                d.width,
                d.height,
                human_size(d.file_bytes),
                self.cam.zoom * 100.0,
                self.index + 1,
                self.files.len().max(1)
            ),
        }
    }

    // ---------------- 标题栏 ----------------
    fn title_bar(&mut self, ctx: &egui::Context) {
        let theme = self.theme;
        let mut toggle_max = false;
        egui::TopBottomPanel::top("titlebar")
            .exact_height(TITLE_H)
            .frame(egui::Frame::none().fill(theme.bg).inner_margin(egui::Margin::symmetric(8.0, 0.0)))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    paint_app_icon(ui.painter(), ir, &theme);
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
                        .unwrap_or_else(|| "图片查看器".into());
                    ui.label(egui::RichText::new(name).size(12.5).color(theme.text));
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
                        let drag = ui.allocate_response(
                            ui.available_size_before_wrap(),
                            Sense::click_and_drag(),
                        );
                        if drag.drag_started() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                        }
                        if drag.double_clicked() {
                            toggle_max = true;
                        }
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
            self.maximized = !self.maximized;
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(self.maximized));
        }
    }

    // ---------------- 画布 ----------------
    fn canvas_ui(&mut self, ctx: &egui::Context) {
        let theme = self.theme;
        let pool_arc = self.pool.clone();
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(theme.canvas))
            .show(ctx, |ui| {
                let rect = ui.available_rect_before_wrap();
                self.canvas = rect;
                let resp = ui.allocate_rect(rect, Sense::click_and_drag());

                if resp.hovered() {
                    let (scroll, pos) =
                        ui.input(|i| (i.smooth_scroll_delta.y, i.pointer.hover_pos()));
                    if scroll.abs() > 0.1 {
                        let anchor = pos.unwrap_or(rect.center());
                        self.zoom_at(anchor, (scroll * 0.0015).exp());
                    }
                }
                if resp.dragged_by(egui::PointerButton::Primary) {
                    let d = resp.drag_delta();
                    self.cam.offset[0] += d.x;
                    self.cam.offset[1] += d.y;
                }
                if resp.double_clicked() {
                    if let Some(d) = &self.doc {
                        self.cam = Camera::fit(d.width, d.height, self.fit_area());
                    }
                }
                if !ctx.wants_keyboard_input() && !self.show_thumbs {
                    if ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                        self.next(1);
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                        self.next(-1);
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Num0)) {
                        if let Some(d) = &self.doc {
                            self.cam = Camera::fit(d.width, d.height, self.fit_area());
                        }
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Num1)) {
                        self.zoom_to(1.0);
                    }
                }
                if !ctx.wants_keyboard_input()
                    && !self.show_thumbs
                    && ui.input(|i| i.key_pressed(egui::Key::Tab))
                {
                    self.toggle_thumbs(ctx);
                }

                ui.painter().rect_filled(rect, Rounding::ZERO, theme.canvas);
                self.pump_tiles(ctx);

                if let Some(doc) = self.doc.clone() {
                    let ppp = ctx.pixels_per_point();
                    let mut need: Vec<TileKey> = Vec::new();
                    let mut ready = false;
                    let mut verts = Vec::new();
                    let mut draws = Vec::new();
                    {
                        let mut pool = pool_arc.lock().unwrap_or_else(|e| e.into_inner());
                        let fb = render::build_frame(
                            &doc,
                            &self.cam,
                            [rect.width(), rect.height()],
                            ppp,
                            &mut pool,
                            self.frame_no,
                        );
                        need = fb.visible;
                        ready = fb.tiles_needed > 0 && need.iter().all(|k| pool.contains(k));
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
                    if self.full_quality_at.is_none() && ready {
                        self.full_quality_at = Some(Instant::now());
                    }
                    if let Some(w) = &mut self.worker {
                        let pool = pool_arc.lock().unwrap_or_else(|e| e.into_inner());
                        for k in &need {
                            if !pool.contains(k) {
                                w.request(*k);
                            }
                        }
                    }
                    if self.worker.as_ref().map(|w| w.inflight_count() > 0).unwrap_or(false) {
                        ctx.request_repaint();
                    }
                } else {
                    let msg = if self.load_rx.is_some() {
                        "正在打开…"
                    } else {
                        "拖入图片，或按 Tab 调出缩略图"
                    };
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        msg,
                        FontId::proportional(14.0),
                        theme.text_dim,
                    );
                }

                if let Some(f) = ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()))
                {
                    self.open_path(f);
                }
            });
    }

    fn toggle_thumbs(&mut self, ctx: &egui::Context) {
        self.show_thumbs = !self.show_thumbs;
        if self.show_thumbs {
            self.thumb_sel = self.index;
            self.start_thumbs(ctx);
        }
    }

    fn start_thumbs(&mut self, ctx: &egui::Context) {
        if self.files.is_empty() || self.thumb_rx.is_some() {
            return;
        }
        if self.thumbs.len() != self.files.len() {
            self.thumbs = vec![None; self.files.len()];
        }
        let (tx, rx) = channel();
        let files = self.files.clone();
        let cur = self.index;
        let ctx2 = ctx.clone();
        std::thread::Builder::new()
            .name("thumbs".into())
            .spawn(move || {
                let mut order: Vec<usize> = (0..files.len()).collect();
                order.sort_by_key(|i| if *i == cur { 0 } else { 1 });
                for i in order {
                    if let Some((w, h, bgra)) = decode::decode_thumb(&files[i], 160) {
                        if tx.send((i, w, h, bgra)).is_err() {
                            return;
                        }
                        ctx2.request_repaint();
                    }
                }
            })
            .ok();
        self.thumb_rx = Some(rx);
    }

    fn pump_tiles(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.load_rx {
            match rx.try_recv() {
                Ok(LoadMsg::Ok(b)) => {
                    let (p, d) = *b;
                    self.install_doc(p, d, None);
                }
                Ok(LoadMsg::Err(e)) => {
                    self.error = Some((e, Instant::now()));
                    self.load_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.load_rx = None,
                Err(_) => ctx.request_repaint(),
            }
        }
        let pool_arc = self.pool.clone();
        let device = self.rs.device.clone();
        let queue = self.rs.queue.clone();
        let frame_no = self.frame_no;
        let mut got = false;
        if let Some(w) = &mut self.worker {
            let results = w.poll(8);
            if !results.is_empty() {
                let mut pool = pool_arc.lock().unwrap_or_else(|e| e.into_inner());
                for r in results {
                    pool.insert(&device, &queue, r.key, r.tw, r.th, &r.data, frame_no);
                }
                got = true;
            }
            if w.inflight_count() > 0 {
                ctx.request_repaint();
            }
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
    }

    fn zoom_to(&mut self, z: f32) {
        let c = self.canvas.center();
        self.zoom_at(c, z / self.cam.zoom.max(1e-6));
    }

    // ---------------- 浮动工具条 + 状态行 ----------------
    fn toolbar(&mut self, ctx: &egui::Context) {
        // 设置页占满内容区时，浮动工具条与状态行让位
        if self.show_settings {
            return;
        }
        let theme = self.theme;
        let has_doc = self.doc.is_some();
        let items: [ToolItem; 9] = [
            ToolItem { act: Act::Fit, icon: Icon::Fit, label: "适应窗口", hint: "适应窗口（0）", enabled: has_doc },
            ToolItem { act: Act::OneToOne, icon: Icon::Ratio, label: "1:1", hint: "1:1（1）", enabled: has_doc },
            ToolItem { act: Act::Rotate, icon: Icon::Rotate, label: "旋转", hint: "旋转（下一阶段）", enabled: false },
            ToolItem { act: Act::Flip, icon: Icon::Flip, label: "翻转", hint: "翻转（下一阶段）", enabled: false },
            ToolItem { act: Act::Crop, icon: Icon::Crop, label: "裁切", hint: "裁切（下一阶段）", enabled: false },
            ToolItem { act: Act::Resize, icon: Icon::Resize, label: "改尺寸", hint: "修改尺寸（下一阶段）", enabled: false },
            ToolItem { act: Act::SaveAs, icon: Icon::SaveAs, label: "另存为", hint: "另存为（下一阶段）", enabled: false },
            ToolItem { act: Act::Slideshow, icon: Icon::Play, label: "幻灯片", hint: "幻灯片（下一阶段）", enabled: false },
            ToolItem { act: Act::Settings, icon: Icon::Gear, label: "设置", hint: "设置", enabled: true },
        ];

        let avail = (ctx.screen_rect().width() - 32.0).max(120.0);
        let full_w = 9.0 * 50.0 + 20.0;
        let icon_w = 9.0 * 38.0 + 20.0;
        let labels = avail >= full_w;
        let overflow = avail < icon_w;

        // 工具条紧贴图片下沿；图片本身贴近窗口底部时，回落到底部安全位置，不压状态行。
        let screen = ctx.screen_rect();
        let img_bottom = match &self.doc {
            Some(d) => {
                self.canvas.top() + self.cam.offset[1] + d.height as f32 * self.cam.zoom
            }
            None => self.canvas.center().y,
        };
        let bar_h = BAR_H;
        let lowest = screen.bottom() - STATUS_H - 10.0 - bar_h;
        let bar_top = (img_bottom + 12.0)
            .min(lowest)
            .max(self.canvas.top() + 8.0);

        let mut pending: Option<Act> = None;
        egui::Area::new(egui::Id::new("floating_bar"))
            .anchor(Align2::CENTER_TOP, Vec2::new(0.0, bar_top))
            .order(egui::Order::Middle)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(theme.bar)
                    .stroke(Stroke::new(1.0, theme.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(egui::Margin::symmetric(8.0, 6.0))
                    .shadow(egui::epaint::Shadow {
                        offset: Vec2::new(0.0, 6.0),
                        blur: 18.0,
                        spread: 0.0,
                        color: theme.shadow,
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let keep = if overflow { items.len() - 3 } else { items.len() };
                            for it in items.iter().take(keep) {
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

        egui::Area::new(egui::Id::new("status_line"))
            .anchor(
                Align2::CENTER_TOP,
                Vec2::new(0.0, bar_top + bar_h + 2.0),
            )
            .order(egui::Order::Middle)
            .interactable(false)
            .show(ctx, |ui| {
                // 只读状态文字必须单行，窗口再窄也不许换行
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(self.status_text()).size(11.0).color(theme.text_dim),
                    )
                    .extend(),
                );
            });

        if let Some(a) = pending {
            match a {
                Act::Fit => {
                    if let Some(d) = self.doc.clone() {
                        self.cam = Camera::fit(d.width, d.height, self.fit_area());
                    }
                }
                Act::OneToOne => self.zoom_to(1.0),
                Act::Settings => self.show_settings = true,
                _ => {}
            }
        }
    }

    // ---------------- 设置（左侧分类 + 右侧内容 + 底部按钮） ----------------
    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        const CATS: [&str; 5] = ["常规", "文件关联", "外观", "插件", "快捷键"];
        let theme = self.theme;
        let screen = ctx.screen_rect();
        let page_pos = Pos2::new(screen.left(), screen.top() + TITLE_H);
        let page_size = Vec2::new(screen.width(), (screen.height() - TITLE_H).max(200.0));
        let mut open = true;
        let mut close = false;
        let mut reset = false;
        egui::Window::new("设置页")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .fixed_pos(page_pos)
            .fixed_size(page_size)
            .frame(
                egui::Frame::none()
                    .fill(theme.bg)
                    .inner_margin(egui::Margin::symmetric(0.0, 0.0)),
            )
            .show(ctx, |ui| {
                // 页头
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    ui.label(
                        egui::RichText::new("设置")
                            .size(13.0)
                            .strong()
                            .color(theme.text),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(8.0);
                        if win_btn(ui, WinGlyph::Close, &theme, false).clicked() {
                            close = true;
                        }
                    });
                });
                ui.add_space(6.0);
                let _hline = |ui: &mut egui::Ui| {
                    let r = ui.available_rect_before_wrap();
                    let y = r.top();
                    let line = Rect::from_min_size(
                        Pos2::new(r.left(), y),
                        Vec2::new(r.width(), 1.0),
                    );
                    ui.painter().rect_filled(line, Rounding::ZERO, theme.border);
                    ui.add_space(1.0);
                };
                _hline(ui);

                // 主体：左侧分类 + 右侧内容
                let body_h = (page_size.y - 60.0 - BOTTOM_H).max(160.0);
                ui.horizontal_top(|ui| {
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.set_width(96.0);
                        ui.add_space(8.0);
                        for (i, name) in CATS.iter().enumerate() {
                            let sel = self.settings_cat == i;
                            let btn = egui::Button::new(
                                egui::RichText::new(*name).size(12.5).color(if sel {
                                    theme.accent
                                } else {
                                    theme.text
                                }),
                            )
                            .fill(if sel { theme.hover } else { Color32::TRANSPARENT })
                            .stroke(Stroke::NONE)
                            .rounding(Rounding::same(6.0))
                            .min_size(Vec2::new(96.0, 26.0));
                            if ui.add(btn).clicked() {
                                self.settings_cat = i;
                            }
                            ui.add_space(2.0);
                        }
                    });
                    let (vr, _) =
                        ui.allocate_exact_size(Vec2::new(1.0, body_h), Sense::hover());
                    ui.painter().rect_filled(vr, Rounding::ZERO, theme.border);
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        ui.set_width((page_size.x - 150.0).max(300.0));
                        egui::ScrollArea::vertical()
                            .max_height(body_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.add_space(8.0);
                                match self.settings_cat {
                                    0 => self.cat_general(ui),
                                    1 => self.assoc_section(ui),
                                    2 => self.cat_appearance(ui),
                                    3 => self.cat_plugins(ui),
                                    _ => cat_shortcuts(ui, &theme),
                                }
                                ui.add_space(12.0);
                            });
                    });
                });

                // 底部操作栏：右对齐，主按钮在最右
                let _ = &theme.border;
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    let r = ui.available_rect_before_wrap();
                    let line =
                        Rect::from_min_size(r.min, Vec2::new(r.width() - 12.0, 1.0));
                    ui.painter().rect_filled(line, Rounding::ZERO, theme.border);
                });
                ui.allocate_ui_with_layout(
                    Vec2::new(page_size.x, BOTTOM_H),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.add_space(14.0);
                        let done = egui::Button::new(
                            egui::RichText::new("完成").color(theme.accent),
                        )
                        .fill(theme.hover)
                        .stroke(Stroke::new(1.0, theme.accent))
                        .rounding(Rounding::same(6.0))
                        .min_size(Vec2::new(76.0, 28.0));
                        if ui.add(done).clicked() {
                            close = true;
                        }
                        ui.add_space(8.0);
                        let back = egui::Button::new(egui::RichText::new("恢复默认").color(theme.text))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::new(1.0, theme.border))
                            .rounding(Rounding::same(6.0))
                            .min_size(Vec2::new(84.0, 28.0));
                        if ui.add(back).clicked() {
                            reset = true;
                        }
                    },
                );
            });
        if reset {
            let theme_str = self.settings.theme_str.clone();
            self.settings = Settings::default();
            self.settings.theme_str = theme_str;
            self.settings.first_run_done = true;
            let _ = self.settings.save();
            self.theme = Theme::of(ThemeMode::parse(&self.settings.theme_str));
            self.theme.apply(ctx);
        }
        if close || !open {
            self.show_settings = false;
        }
    }

    fn cat_general(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme;
        ui.label(egui::RichText::new("常规").strong());
        ui.add_space(4.0);
        let mut mb = self.settings.cache_mb as f32;
        if ui
            .add(
                egui::Slider::new(&mut mb, 128.0..=2048.0)
                    .suffix(" MB")
                    .text("瓦片纹理池上限"),
            )
            .changed()
        {
            self.settings.cache_mb = mb as u64;
            let _ = self.settings.save();
        }
        let mut mp = self.settings.max_decode_mp;
        if ui
            .add(egui::Slider::new(&mut mp, 32..=800).suffix(" MP").text("单图解码上限"))
            .changed()
        {
            self.settings.max_decode_mp = mp;
            let _ = self.settings.save();
        }
        let mut fit = self.settings.fit_on_open;
        if ui.checkbox(&mut fit, "打开时自动适应窗口").changed() {
            self.settings.fit_on_open = fit;
            let _ = self.settings.save();
        }
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(format!("设置文件：{}", crate::settings::path().display()))
                .size(10.5)
                .color(theme.text_dim),
        );
    }

    fn cat_appearance(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme;
        ui.label(egui::RichText::new("主题").strong());
        ui.add_space(4.0);
        let mut mode = theme.mode;
        ui.horizontal(|ui| {
            if ui.selectable_label(mode == ThemeMode::Dark, "深色").clicked() {
                mode = ThemeMode::Dark;
            }
            if ui.selectable_label(mode == ThemeMode::Light, "浅色").clicked() {
                mode = ThemeMode::Light;
            }
        });
        if mode != theme.mode {
            self.settings.theme_str = mode.as_str().to_string();
            self.theme = Theme::of(mode);
            self.theme.apply(ui.ctx());
            let _ = self.settings.save();
        }
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new("强调色固定为 #4C9EFF，两套主题共用。")
                .size(10.5)
                .color(theme.text_dim),
        );
        let (r, _) = ui.allocate_exact_size(Vec2::new(120.0, 18.0), Sense::hover());
        ui.painter().rect_filled(r, Rounding::same(4.0), theme.accent);
    }

    fn cat_plugins(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme;
        ui.label(egui::RichText::new("插件").strong());
        ui.add_space(4.0);
        if self.plugins.plugins.is_empty() {
            ui.label(
                egui::RichText::new(
                    "插件加载器与 SVG 示例插件安排在下一阶段；目录预留：plugins\\<id>\\plugin.toml",
                )
                .size(11.0)
                .color(theme.text_dim),
            );
        }
        let mut changes: Vec<(String, bool)> = Vec::new();
        for p in &self.plugins.plugins {
            let mut on = self.settings.plugin_on(&p.manifest.id, p.manifest.enabled_by_default);
            let label = format!("{}  v{}  [{}]", p.manifest.name, p.manifest.version, p.manifest.kind);
            if ui.checkbox(&mut on, label).changed() {
                changes.push((p.manifest.id.clone(), on));
            }
        }
        for (id, on) in changes {
            self.settings.plugin_enabled.insert(id, on);
            let _ = self.settings.save();
        }
        for (id, why) in &self.plugins.skipped {
            ui.label(
                egui::RichText::new(format!("跳过 {id}：{why}")).size(10.5).color(theme.text_dim),
            );
        }
    }

    /// 文件关联分区：方形复选框（首行三态全选）+ 每行右侧当前默认程序。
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

        ui.label(egui::RichText::new("文件关联").strong());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if check_square(ui, all_state, "全选", &theme).clicked() {
                pending = Some(if all_state == Tri::On {
                    Vec::new()
                } else {
                    groups.iter().flat_map(|g| g.exts.iter().map(|e| e.to_string())).collect()
                });
            }
            ui.label(
                egui::RichText::new(format!("已选 {} / {}", sel, total))
                    .size(11.0)
                    .color(theme.text_dim),
            );
        });
        for g in groups {
            ui.horizontal(|ui| {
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
                    ui.label(
                        egui::RichText::new(crate::assoc::current_default_label(g.exts))
                            .size(11.0)
                            .color(theme.text_dim),
                    );
                });
            });
        }
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(
                "勾选 = 点「设为默认」时一并发起关联请求（由你在系统弹窗里勾「始终使用」）；取消勾选 = 不再为该格式注册 ProgID 与右键项，并清理已注册项。",
            )
            .size(10.5)
            .color(theme.text_dim),
        );
        ui.label(
            egui::RichText::new(
                "程序无法单方面把默认还给别的程序（UserChoice 有哈希保护）；取消勾选后如果本程序仍是当前默认，需到系统设置里改回。",
            )
            .size(10.5)
            .color(theme.danger.gamma_multiply(0.9)),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let label = format!("设为默认（已选 {} 项）…", sel);
            if ui.add(egui::Button::new(label).fill(theme.accent)).clicked() {
                self.launch_assoc_dialog();
            }
            if ui.button("系统默认应用设置").clicked() {
                crate::assoc::open_default_apps_settings();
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
        let sample = self
            .doc
            .as_ref()
            .map(|d| d.path.clone())
            .unwrap_or_else(crate::assoc::sample_png);
        if let Err(e) = crate::assoc::open_with_dialog(&sample) {
            self.error = Some((format!("打开方式对话框失败：{e}"), Instant::now()));
        }
        self.settings.assoc_prompted = true;
        let _ = self.settings.save();
    }

    // ---------------- 首次启动引导 ----------------
    fn wizard_ui(&mut self, ctx: &egui::Context) {
        let Some(step) = self.wizard else { return };
        let theme = self.theme;
        let mut next = false;
        let mut back = false;
        let mut finish = false;
        egui::Area::new(egui::Id::new("wizard_scrim"))
            .order(egui::Order::Foreground)
            .fixed_pos(Pos2::ZERO)
            .show(ctx, |ui| {
                ui.allocate_response(ctx.screen_rect().size(), Sense::click_and_drag());
                ui.painter().rect_filled(
                    ctx.screen_rect(),
                    Rounding::ZERO,
                    Color32::from_black_alpha(150),
                );
            });
        egui::Area::new(egui::Id::new("wizard_card"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .order(egui::Order::Tooltip)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(theme.bar)
                    .stroke(Stroke::new(1.0, theme.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(egui::Margin::symmetric(18.0, 16.0))
                    .shadow(egui::epaint::Shadow {
                        offset: Vec2::new(0.0, 8.0),
                        blur: 22.0,
                        spread: 0.0,
                        color: theme.shadow,
                    })
                    .show(ui, |ui| {
                ui.set_width(430.0);
                let head = |ui: &mut egui::Ui, s: &str| {
                    ui.label(egui::RichText::new(s).size(15.0).strong().color(theme.text));
                };
                match step {
                    0 => {
                        head(ui, "这是一个自用的图片查看器");
                        ui.add_space(8.0);
                        for line in [
                            "滚轮缩放、拖动平移、双击适应窗口",
                            "← / → 切换图片，Tab 调出缩略图浮层",
                            "编辑只保存副本，永不覆盖原图",
                        ] {
                            ui.label(
                                egui::RichText::new(format!("·  {line}"))
                                    .size(12.0)
                                    .color(theme.text),
                            );
                        }
                    }
                    1 => {
                        head(ui, "默认图片打开方式（可选）");
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(
                                "弹出系统「打开方式」，勾选「始终使用」即可；不想改可以跳过，以后在设置里再设。",
                            )
                            .size(12.0)
                            .color(theme.text),
                        );
                        ui.add_space(8.0);
                        let b = egui::Button::new(
                            egui::RichText::new("立即设置…").size(12.0).color(theme.text),
                        )
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::new(1.0, theme.border))
                        .rounding(Rounding::same(6.0));
                        if ui.add(b).clicked() {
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
                    let main = egui::Button::new(
                        egui::RichText::new(main_label)
                            .size(12.0)
                            .color(Color32::WHITE),
                    )
                    .fill(theme.accent)
                    .stroke(Stroke::NONE)
                    .rounding(Rounding::same(6.0))
                    .min_size(Vec2::new(78.0, 28.0));
                    if ui.add(main).clicked() {
                        if last {
                            finish = true;
                        } else {
                            next = true;
                        }
                    }
                    let ghost = |label: &str| {
                        egui::Button::new(
                            egui::RichText::new(label.to_owned())
                                .size(12.0)
                                .color(theme.text_dim),
                        )
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .rounding(Rounding::same(6.0))
                        .min_size(Vec2::new(64.0, 28.0))
                    };
                    if step > 0 && ui.add(ghost("上一步")).clicked() {
                        back = true;
                    }
                    if !last && ui.add(ghost("跳过")).clicked() {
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

    // ---------------- 缩略图浮层 ----------------
    fn thumbs_overlay(&mut self, ctx: &egui::Context) {
        if !self.show_thumbs {
            return;
        }
        let theme = self.theme;
        if let Some(rx) = &self.thumb_rx {
            let mut alive = true;
            while let Ok((i, w, h, bgra)) = rx.try_recv() {
                let mut rgba = Vec::with_capacity(bgra.len());
                for p in bgra.chunks_exact(4) {
                    rgba.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
                }
                let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                let tex = ctx.load_texture(format!("thumb{i}"), img, egui::TextureOptions::LINEAR);
                if i < self.thumbs.len() {
                    self.thumbs[i] = Some(tex);
                }
            }
            if let Err(std::sync::mpsc::TryRecvError::Disconnected) = rx.try_recv() {
                alive = false;
            }
            if !alive {
                self.thumb_rx = None;
            }
            ctx.request_repaint();
        }

        let screen = ctx.screen_rect();
        let cols = (((screen.width() - 80.0) / 154.0).floor() as usize).max(1);
        let cell_w = 144.0;
        let cell_h = 116.0;
        let gap = 10.0;
        let grid_w = (cols as f32 * (cell_w + gap) - gap).min(screen.width() - 60.0);
        let rows = (self.files.len() + cols - 1) / cols.max(1);
        let grid_h = (rows as f32 * (cell_h + gap) - gap).min(screen.height() - 120.0);
        let grid_rect = Rect::from_center_size(screen.center(), Vec2::new(grid_w, grid_h.max(120.0)));
        let mut open_idx: Option<usize> = None;
        let mut close = false;

        // 半透明遮罩单独一层，点击遮罩关闭
        egui::Area::new(egui::Id::new("thumbs_scrim"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let r = ui.allocate_response(screen.size(), Sense::click());
                if r.clicked() {
                    close = true;
                }
                ui.painter().rect_filled(
                    screen,
                    Rounding::ZERO,
                    Color32::from_black_alpha(178),
                );
            });

        // 网格在遮罩之上（更高的 Order），固定居中，自带滚动
        egui::Area::new(egui::Id::new("thumbs_grid"))
            .order(egui::Order::Tooltip)
            .fixed_pos(grid_rect.min)
            .show(ctx, |ui| {
                ui.set_max_size(grid_rect.size());
                egui::Frame::none().show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(grid_rect.height())
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Grid::new("thumb_grid")
                                .spacing([gap, gap])
                                .show(ui, |ui| {
                                    for (i, p) in self.files.iter().enumerate() {
                                        if i % cols == 0 && i > 0 {
                                            ui.end_row();
                                        }
                                        let (cell, resp) = ui.allocate_exact_size(
                                            Vec2::new(cell_w, cell_h),
                                            Sense::click(),
                                        );
                                        let is_cur = i == self.index;
                                        let is_sel = i == self.thumb_sel;
                                        let bg = if is_cur || is_sel {
                                            theme.hover
                                        } else {
                                            theme.bar
                                        };
                                        ui.painter().rect_filled(
                                            cell,
                                            Rounding::same(8.0),
                                            bg,
                                        );
                                        if is_cur || is_sel {
                                            ui.painter().rect_stroke(
                                                cell,
                                                Rounding::same(8.0),
                                                Stroke::new(
                                                    if is_cur { 2.0 } else { 1.0 },
                                                    theme.accent,
                                                ),
                                            );
                                        }
                                        if resp.hovered() {
                                            self.thumb_sel = i;
                                        }
                                        let img_rect = Rect::from_min_size(
                                            cell.min + Vec2::new(8.0, 8.0),
                                            Vec2::new(128.0, 84.0),
                                        );
                                        match self.thumbs.get(i) {
                                            Some(Some(tex)) => {
                                                let sz = tex.size_vec2();
                                                let scale = (img_rect.width() / sz.x)
                                                    .min(img_rect.height() / sz.y);
                                                let draw = Rect::from_center_size(
                                                    img_rect.center(),
                                                    sz * scale,
                                                );
                                                ui.painter().image(
                                                    tex.id(),
                                                    draw,
                                                    Rect::from_min_max(
                                                        Pos2::ZERO,
                                                        Pos2::new(1.0, 1.0),
                                                    ),
                                                    Color32::WHITE,
                                                );
                                            }
                                            _ => {
                                                ui.painter().rect_filled(
                                                    img_rect,
                                                    Rounding::same(4.0),
                                                    theme.canvas,
                                                );
                                            }
                                        }
                                        let name = p
                                            .file_name()
                                            .map(|s| s.to_string_lossy().into_owned())
                                            .unwrap_or_default();
                                        let short: String = name.chars().take(16).collect();
                                        ui.painter().text(
                                            Pos2::new(cell.center().x, cell.bottom() - 12.0),
                                            Align2::CENTER_CENTER,
                                            short,
                                            FontId::proportional(10.0),
                                            if is_cur {
                                                theme.accent
                                            } else {
                                                theme.text_dim
                                            },
                                        );
                                        if resp.clicked() {
                                            open_idx = Some(i);
                                        }
                                    }
                                });
                        });
                });
            });

        let (esc, tab, enter) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Tab),
                i.key_pressed(egui::Key::Enter),
            )
        });
        if esc || tab || close {
            self.show_thumbs = false;
        }
        if !self.files.is_empty() {
            let mut sel = self.thumb_sel.min(self.files.len() - 1);
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                sel = sel.saturating_sub(1);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                sel = (sel + 1).min(self.files.len() - 1);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                sel = sel.saturating_sub(cols);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                sel = (sel + cols).min(self.files.len() - 1);
            }
            self.thumb_sel = sel;
            if enter {
                open_idx = Some(sel);
            }
        }
        if let Some(i) = open_idx {
            self.show_thumbs = false;
            self.index = i;
            let p = self.files[i].clone();
            self.open_path(p);
        }
    }

    fn toast(&mut self, ctx: &egui::Context) {
        let Some((msg, t)) = &self.error else { return };
        if t.elapsed().as_secs_f32() > 6.0 {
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
                    .fill(theme.bar)
                    .stroke(Stroke::new(1.0, theme.border))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new(msg).size(12.0).color(theme.text));
                    });
            });
        ctx.request_repaint();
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
                            self.theme = Theme::of(ThemeMode::Light);
                            self.theme.apply(ctx);
                        }
                        2 => {
                            self.settings.theme_str = "dark".into();
                            self.theme = Theme::of(ThemeMode::Dark);
                            self.theme.apply(ctx);
                            self.show_thumbs = true;
                            self.start_thumbs(ctx);
                        }
                        _ => {
                            self.show_thumbs = false;
                            self.show_settings = true;
                            self.settings_cat = 1;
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
                let thumbs_ready = self.shot_step != 2 || self.thumbs.len() >= 4;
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
                    std::process::exit(0);
                }
                ctx.request_repaint();
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame_no += 1;
        self.title_bar(ctx);
        self.canvas_ui(ctx);
        self.toolbar(ctx);
        self.thumbs_overlay(ctx);
        self.settings_window(ctx);
        self.wizard_ui(ctx);
        self.toast(ctx);
        self.bench_step(ctx);
        self.shot_step(ctx);
        self.first_frame_done = true;
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let c = self.theme.bg;
        [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, 1.0]
    }
}

// ---------------- 辅助 ----------------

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
    ui.label(egui::RichText::new("快捷键").strong());
    ui.add_space(4.0);
    egui::Grid::new("keys").num_columns(2).spacing([18.0, 6.0]).show(ui, |ui| {
        for (k, v) in [
            ("← / →", "上一张 / 下一张"),
            ("Tab", "缩略图浮层（Esc 关闭）"),
            ("0", "适应窗口"),
            ("1", "100%"),
            ("滚轮", "以光标为中心缩放"),
            ("拖动", "平移"),
            ("双击", "适应窗口"),
        ] {
            ui.label(egui::RichText::new(k).monospace().color(theme.accent));
            ui.label(v);
            ui.end_row();
        }
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tri {
    Off,
    On,
    Mixed,
}

fn check_square(ui: &mut egui::Ui, st: Tri, label: &str, theme: &Theme) -> egui::Response {
    let font = FontId::proportional(12.5);
    let galley = ui.fonts(|f| f.layout_no_wrap(label.to_string(), font.clone(), theme.text));
    let w = 22.0 + galley.size().x;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 20.0), Sense::click());
    let box_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 2.0, rect.center().y - 6.0),
        Vec2::splat(12.0),
    );
    if st != Tri::Off {
        let fill = if st == Tri::On { theme.accent } else { theme.accent.gamma_multiply(0.6) };
        ui.painter().rect_filled(box_rect, Rounding::same(2.0), fill);
    }
    let border = if resp.hovered() { theme.accent } else { theme.border };
    ui.painter().rect_stroke(box_rect, Rounding::same(2.0), Stroke::new(1.0, border));
    match st {
        Tri::On => {
            ui.painter().line_segment(
                [
                    box_rect.left_top() + Vec2::new(2.5, 6.0),
                    box_rect.center() + Vec2::new(-1.0, 2.5),
                ],
                Stroke::new(1.6, Color32::WHITE),
            );
            ui.painter().line_segment(
                [
                    box_rect.center() + Vec2::new(-1.0, 2.5),
                    box_rect.right_top() + Vec2::new(-2.0, -2.0),
                ],
                Stroke::new(1.6, Color32::WHITE),
            );
        }
        Tri::Mixed => {
            ui.painter().line_segment(
                [
                    box_rect.left_center() + Vec2::new(2.5, 0.0),
                    box_rect.right_center() - Vec2::new(2.5, 0.0),
                ],
                Stroke::new(1.6, Color32::WHITE),
            );
        }
        Tri::Off => {}
    }
    ui.painter().text(
        Pos2::new(box_rect.right() + 6.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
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
    let color = if resp.hovered() && danger { Color32::WHITE } else { theme.text_dim };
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











