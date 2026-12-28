//! 渲染层：与 egui 共享同一个 `wgpu::Device/Queue`（eframe 的 RenderState），
//! 通过 `egui_wgpu::Callback` 在 egui 自己的 RenderPass 里直接画瓦片纹理，不上传中间贴图。
//!
//! 关键点：
//! - egui-wgpu 在调用 `paint` 前会把 viewport 设成回调矩形、scissor 设成剪裁矩形，
//!   因此顶点坐标以「回调矩形左上角」为原点，uniform 里传 viewport 的物理像素尺寸。
//! - wgpu 22 的 `BindGroup` 不是 `Clone`，所以瓦片池用 `Arc<Mutex<TilePool>>` 在
//!   主线程（上传）与绘制回调（读取）之间共享。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use eframe::egui;
use eframe::egui_wgpu::{self, CallbackTrait, ScreenDescriptor};
use eframe::wgpu;

use crate::tiler::{Doc, TileKey, TILE};

const SHADER: &str = r#"
struct Uni { size: vec2<f32>, _pad: vec2<f32> };
@group(0) @binding(0) var<uniform> u: Uni;
@group(1) @binding(0) var t: texture_2d<f32>;
@group(1) @binding(1) var s: sampler;

struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs(@location(0) p: vec2<f32>, @location(1) uv: vec2<f32>) -> VsOut {
  var o: VsOut;
  o.pos = vec4<f32>(p.x / u.size.x * 2.0 - 1.0, 1.0 - p.y / u.size.y * 2.0, 0.0, 1.0);
  o.uv = uv;
  return o;
}

@fragment
fn fs(i: VsOut) -> @location(0) vec4<f32> {
  return textureSample(t, s, i.uv);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    size: [f32; 2],
    _pad: [f32; 2],
}

/// 一块瓦片在 GPU 上的驻留。
pub struct TileGpu {
    pub bind: wgpu::BindGroup,
    pub w: u32,
    pub h: u32,
    pub bytes: u64,
    pub last_used: u64,
}

/// 绘制指令：一次 draw 对应一块瓦片。
#[derive(Clone, Copy)]
pub struct DrawCmd {
    pub key: TileKey,
    pub first: u32,
    pub count: u32,
}

/// 瓦片纹理池：LRU 淘汰，按字节记账。自己持有纹理绑定布局与采样器。
pub struct TilePool {
    bgl: Arc<wgpu::BindGroupLayout>,
    sampler: wgpu::Sampler,
    format: wgpu::TextureFormat,
    map: HashMap<TileKey, TileGpu>,
    bytes: u64,
    max_bytes: u64,
    pub uploads: u64,
    pub upload_bytes: u64,
}

pub type SharedPool = Arc<Mutex<TilePool>>;

impl TilePool {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat, max_mb: u64) -> Self {
        let format = if target_format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let bgl = Arc::new(device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tiles.tex"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        }));
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("tiles.sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        Self {
            bgl,
            sampler,
            format,
            map: HashMap::new(),
            bytes: 0,
            max_bytes: max_mb * 1024 * 1024,
            uploads: 0,
            upload_bytes: 0,
        }
    }

    pub fn bgl(&self) -> Arc<wgpu::BindGroupLayout> {
        self.bgl.clone()
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn contains(&self, k: &TileKey) -> bool {
        self.map.contains_key(k)
    }

    pub fn get(&self, k: &TileKey) -> Option<&TileGpu> {
        self.map.get(k)
    }

    pub fn touch(&mut self, k: &TileKey, frame: u64) {
        if let Some(t) = self.map.get_mut(k) {
            t.last_used = frame;
        }
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.bytes = 0;
    }

    /// 上传一块瓦片。输入是 BGRA（WIC 的 32bppBGRA），这里在 CPU 侧换成 RGBA，
    /// 因为纹理视图格式统一是 RGBA8。
    pub fn insert(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: TileKey,
        tw: u32,
        th: u32,
        bgra: &[u8],
        frame: u64,
    ) {
        if self.map.contains_key(&key) {
            self.touch(&key, frame);
            return;
        }

        let size = wgpu::Extent3d { width: TILE, height: TILE, depth_or_array_layers: 1 };
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tile"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        let mut rgba = vec![0u8; (TILE * TILE * 4) as usize];
        let n = rgba.len().min(bgra.len());
        let mut i = 0;
        while i + 4 <= n {
            rgba[i] = bgra[i + 2];
            rgba[i + 1] = bgra[i + 1];
            rgba[i + 2] = bgra[i];
            rgba[i + 3] = bgra[i + 3];
            i += 4;
        }

        queue.write_texture(
            wgpu::ImageCopyTexture {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &rgba,
            wgpu::ImageDataLayout { offset: 0, bytes_per_row: Some(TILE * 4), rows_per_image: Some(TILE) },
            size,
        );

        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tile.bind"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });

        let bytes = (TILE * TILE * 4) as u64;
        self.bytes += bytes;
        self.uploads += 1;
        self.upload_bytes += bytes;
        self.map.insert(key, TileGpu { bind, w: tw, h: th, bytes, last_used: frame });
        self.evict();
    }

    fn evict(&mut self) {
        while self.bytes > self.max_bytes && self.map.len() > 1 {
            let victim = self.map.iter().min_by_key(|(_, v)| v.last_used).map(|(k, _)| *k);
            match victim {
                Some(k) => {
                    if let Some(v) = self.map.remove(&k) {
                        self.bytes = self.bytes.saturating_sub(v.bytes);
                    }
                }
                None => break,
            }
        }
    }
}

/// 跨帧存活的 GPU 管线资源，放在 `CallbackResources` 里。
pub struct RenderRes {
    pub pipeline: wgpu::RenderPipeline,
    pub uniform_buf: wgpu::Buffer,
    pub uniform_bind: wgpu::BindGroup,
    pub vbuf: wgpu::Buffer,
    pub vbuf_cap: u64,
    pub frame: u64,
}

impl RenderRes {
    pub fn new(rs: &egui_wgpu::RenderState, tex_bgl: Arc<wgpu::BindGroupLayout>) -> Self {
        let device = &rs.device;

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tiles.wgsl"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let bgl_uni = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tiles.uni"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tiles.layout"),
            bind_group_layouts: &[&bgl_uni, &tex_bgl],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tiles.pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: "vs",
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2],
                }],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: "fs",
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: rs.target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tiles.uniform"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tiles.uniform.bind"),
            layout: &bgl_uni,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform_buf.as_entire_binding() }],
        });

        let vbuf_cap = 1024 * 1024;
        let vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tiles.vbuf"),
            size: vbuf_cap,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self { pipeline, uniform_buf, uniform_bind, vbuf, vbuf_cap, frame: 0 }
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, verts: &[Vertex], size_px: [f32; 2]) {
        let need = vertex_bytes(verts).max(16);
        if need > self.vbuf_cap {
            self.vbuf_cap = need.next_power_of_two();
            self.vbuf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tiles.vbuf"),
                size: self.vbuf_cap,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !verts.is_empty() {
            queue.write_buffer(&self.vbuf, 0, bytemuck::cast_slice(verts));
        }
        let u = Uniforms { size: size_px, _pad: [0.0, 0.0] };
        queue.write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&u));
        self.frame += 1;
    }
}

fn vertex_bytes(v: &[Vertex]) -> u64 {
    (v.len() * std::mem::size_of::<Vertex>()) as u64
}

/// 传给 egui 的绘制回调。
pub struct TilesCallback {
    pub verts: Vec<Vertex>,
    pub draws: Vec<DrawCmd>,
    pub size_px: [f32; 2],
    pub pool: SharedPool,
}

impl CallbackTrait for TilesCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        res: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(r) = res.get_mut::<RenderRes>() {
            r.upload(device, queue, &self.verts, self.size_px);
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        res: &egui_wgpu::CallbackResources,
    ) {
        let Some(r) = res.get::<RenderRes>() else { return };
        if self.draws.is_empty() {
            return;
        }
        let pool = match self.pool.lock() {
            Ok(p) => p,
            Err(e) => e.into_inner(),
        };
        let n = vertex_bytes(&self.verts);
        if n == 0 {
            return;
        }
        pass.set_pipeline(&r.pipeline);
        pass.set_bind_group(0, &r.uniform_bind, &[]);
        pass.set_vertex_buffer(0, r.vbuf.slice(0..n));
        for d in &self.draws {
            if let Some(t) = pool.get(&d.key) {
                pass.set_bind_group(1, &t.bind, &[]);
                pass.draw(d.first..d.first + d.count, 0..1);
            }
        }
    }
}

/// 视口变换：图像坐标 ↔ 画布点坐标。
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    /// 图像左上角在画布中的位置（点）。
    pub offset: [f32; 2],
    /// 1 图像像素 = zoom 个点。
    pub zoom: f32,
}

impl Camera {
    /// 把图像等比放进画布内的「可用区域」`area = [x0, y0, w, h]`（画布局部坐标，点），
    /// 并在该区域内水平/垂直居中——左右边距、上下边距对称，不会再出现贴边或偏向一侧。
    pub fn fit(img_w: u32, img_h: u32, area: [f32; 4]) -> Self {
        if img_w == 0 || img_h == 0 || area[2] <= 0.0 || area[3] <= 0.0 {
            return Self { offset: [0.0, 0.0], zoom: 1.0 };
        }
        let z = (area[2] / img_w as f32).min(area[3] / img_h as f32).min(1.0);
        let zoom = if z.is_finite() && z > 0.0 { z } else { 1.0 };
        let iw = img_w as f32 * zoom;
        let ih = img_h as f32 * zoom;
        let offset = [area[0] + (area[2] - iw) * 0.5, area[1] + (area[3] - ih) * 0.5];
        Self { offset, zoom }
    }
}

/// 视口内可见瓦片 + 顶点生成。
pub struct FrameBuild {
    pub verts: Vec<Vertex>,
    pub draws: Vec<DrawCmd>,
    /// 实际用于绘制顶点的瓦片级别
    pub level: u32,
    /// 按当前缩放与画布尺寸应显示的目标级别
    pub target_level: u32,
    /// 目标级别下覆盖视口、需要加载的瓦片
    pub wanted: Vec<TileKey>,
    pub tiles_needed: usize,
}

/// 选级：让 1 瓦片 texel ≈ 1 屏幕像素（宁可略清晰）
fn best_level(doc: &Doc, cam: &Camera, ppp: f32) -> u32 {
    let target = 1.0 / (cam.zoom * ppp).max(1e-6);
    let mut level = 0u32;
    while (1u32 << level) < target as u32 && level + 1 < doc.levels() {
        level += 1;
    }
    level
}

/// 画布内可见的图像区域在当前级别下覆盖到的瓦片。
fn visible_keys(doc: &Doc, cam: &Camera, canvas_size: [f32; 2], level: u32) -> Vec<TileKey> {
    let inv = 1.0 / cam.zoom.max(1e-6);
    let x0 = ((-cam.offset[0]) * inv).max(0.0);
    let y0 = ((-cam.offset[1]) * inv).max(0.0);
    let x1 = ((canvas_size[0] - cam.offset[0]) * inv).min(doc.width as f32);
    let y1 = ((canvas_size[1] - cam.offset[1]) * inv).min(doc.height as f32);
    if x1 <= x0 || y1 <= y0 {
        return Vec::new();
    }
    let (lw, lh) = doc.dims_at(level);
    if lw == 0 || lh == 0 {
        return Vec::new();
    }
    let f = (1u32 << level) as f32;
    let tw_tiles = lw.div_ceil(TILE);
    let th_tiles = lh.div_ceil(TILE);
    let tx0 = ((x0 / f / TILE as f32).floor().max(0.0) as u32).min(tw_tiles.saturating_sub(1));
    let ty0 = ((y0 / f / TILE as f32).floor().max(0.0) as u32).min(th_tiles.saturating_sub(1));
    let tx1 = (((x1 / f) as u32) / TILE).min(tw_tiles.saturating_sub(1));
    let ty1 = (((y1 / f) as u32) / TILE).min(th_tiles.saturating_sub(1));
    let mut keys = Vec::new();
    for ty in ty0..=ty1 {
        for tx in tx0..=tx1 {
            let dx = tx * TILE;
            let dy = ty * TILE;
            if dx >= lw || dy >= lh {
                continue;
            }
            keys.push(TileKey { level, tx, ty });
        }
    }
    keys
}

/// `hold_level`：目标级别瓦片尚未全部就绪时，若给出旧级别（且仍有效）则先用旧级别瓦片顶着画，
/// 避免窗口缩放 / 最大化 / 全屏切换时级别切换瞬间整片空白。
pub fn build_frame(
    doc: &Doc,
    cam: &Camera,
    canvas_size: [f32; 2],
    ppp: f32,
    pool: &mut TilePool,
    frame: u64,
    hold_level: Option<u32>,
) -> FrameBuild {
    let target_level = best_level(doc, cam, ppp);
    let mut level = target_level;
    if let Some(h) = hold_level {
        if h != target_level && h < doc.levels() {
            let tk = visible_keys(doc, cam, canvas_size, target_level);
            if tk.iter().any(|k| !pool.contains(k)) {
                level = h;
            }
        }
    }

    let keys = visible_keys(doc, cam, canvas_size, level);
    let wanted = if level == target_level {
        keys.clone()
    } else {
        visible_keys(doc, cam, canvas_size, target_level)
    };
    let tiles_needed = wanted.len();
    let f = (1u32 << level) as f32;

    let mut verts = Vec::new();
    let mut draws = Vec::new();

    for key in keys {
        let dx = key.tx * TILE;
        let dy = key.ty * TILE;
        let Some((tw, th)) = pool.get(&key).map(|t| (t.w, t.h)) else {
            continue;
        };
        pool.touch(&key, frame);

        // 瓦片在画布中的位置（点 → 物理像素，相对画布左上角）
        let sx = (cam.offset[0] + dx as f32 * f * cam.zoom) * ppp;
        let sy = (cam.offset[1] + dy as f32 * f * cam.zoom) * ppp;
        let sw = (tw as f32 * f * cam.zoom) * ppp;
        let sh = (th as f32 * f * cam.zoom) * ppp;
        let u1 = tw as f32 / TILE as f32;
        let v1 = th as f32 / TILE as f32;

        let first = verts.len() as u32;
        verts.extend_from_slice(&[
            Vertex { pos: [sx, sy], uv: [0.0, 0.0] },
            Vertex { pos: [sx + sw, sy], uv: [u1, 0.0] },
            Vertex { pos: [sx + sw, sy + sh], uv: [u1, v1] },
            Vertex { pos: [sx, sy], uv: [0.0, 0.0] },
            Vertex { pos: [sx + sw, sy + sh], uv: [u1, v1] },
            Vertex { pos: [sx, sy + sh], uv: [0.0, v1] },
        ]);
        draws.push(DrawCmd { key, first, count: 6 });
    }

    FrameBuild { verts, draws, level, target_level, wanted, tiles_needed }
}
