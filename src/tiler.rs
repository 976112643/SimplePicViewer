//! 瓦片金字塔（CPU 侧）。
//!
//! 设计：不为整图预生成所有 mip 级，像素后端只保留一份全分辨率 BGRA
//! （普通图片在内存，大图在临时映射文件），按 `(level, tx, ty)` 需要时才用
//! 盒式滤波下采样出 512×512 瓦片。
//! 好处：内存只多出「当前可见瓦片」，代价是重复缩放时重算（有瓦片缓存兜底）。

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::Arc;

use crate::mapped::PixelSource;

pub const TILE: u32 = 512;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TileKey {
    pub level: u32,
    pub tx: u32,
    pub ty: u32,
}

/// 一张已解码的图（原始方向，未旋转）。
pub struct Doc {
    pub path: PathBuf,
    /// 原始解码宽高（文件像素）。
    pub src_w: u32,
    pub src_h: u32,
    /// EXIF Orientation 1..8（全部支持，见 `orient_src`）；其余值按 1 处理。
    pub orientation: u16,
    /// 显示方向下的宽高。
    pub width: u32,
    pub height: u32,
    /// BGRA8，行优先，stride = src_w * 4。
    pub pixels: PixelSource,
    /// 该图解码耗时（毫秒）。
    pub decode_ms: f64,
    /// 文件字节数。
    pub file_bytes: u64,
    /// 是否来自外挂解码插件（插件 id）。
    pub from_plugin: Option<String>,
    /// 是否存在实际透明像素（任一像素 alpha < 255）。只有为 true 才铺透明棋盘格。
    pub has_alpha: bool,
}

/// 显示方向坐标 → 原始缓冲坐标（EXIF Orientation 1..8 全支持）。
///
/// `dx, dy` 为显示方向（宽 `W` 高 `H`：orientation 5..8 时 W=src_h、H=src_w，否则同源图）；
/// `w, h` 为原始（文件里存的）宽高。
#[inline]
pub fn orient_src(orientation: u16, dx: u32, dy: u32, w: u32, h: u32) -> (u32, u32) {
    match orientation {
        2 => (w - 1 - dx, dy),
        3 => (w - 1 - dx, h - 1 - dy),
        4 => (dx, h - 1 - dy),
        5 => (dy, dx),
        6 => (dy, h - 1 - dx),
        7 => (w - 1 - dy, h - 1 - dx),
        8 => (w - 1 - dy, dx),
        _ => (dx, dy),
    }
}

/// 把原始方向的 BGRA 像素转成显示方向（用于缩略图等不走瓦片管线的场合）。
/// 返回（显示宽、显示高、新像素缓冲）。
pub fn apply_orientation_bgra(w: u32, h: u32, px: &[u8], orientation: u16) -> (u32, u32, Vec<u8>) {
    if orientation <= 1 || orientation > 8 {
        return (w, h, px.to_vec());
    }
    let (dw, dh) = match orientation {
        5..=8 => (h, w),
        _ => (w, h),
    };
    let mut out = vec![0u8; px.len()];
    for dy in 0..dh {
        for dx in 0..dw {
            let (sx, sy) = orient_src(orientation, dx, dy, w, h);
            let so = ((sy as usize) * (w as usize) + sx as usize) * 4;
            let dof = ((dy as usize) * (dw as usize) + dx as usize) * 4;
            out[dof..dof + 4].copy_from_slice(&px[so..so + 4]);
        }
    }
    (dw, dh, out)
}

/// 扫描 BGRA 像素里是否有 alpha < 255 的像素。
pub fn has_transparency(bgra: &[u8]) -> bool {
    bgra.chunks_exact(4).any(|p| p[3] != 255)
}

impl Doc {
    /// 显示方向下的尺寸：90°/270° 时宽高互换。
    pub fn display_dims(src_w: u32, src_h: u32, orientation: u16) -> (u32, u32) {
        match orientation {
            5..=8 => (src_h, src_w),
            _ => (src_w, src_h),
        }
    }

    /// 瓦片层级数：0 级为全分辨率。
    pub fn levels(&self) -> u32 {
        let mut l = 0;
        let mut m = self.width.max(self.height);
        while m > TILE {
            m = (m + 1) / 2;
            l += 1;
        }
        l + 1
    }

    /// 第 level 级的显示尺寸。
    pub fn dims_at(&self, level: u32) -> (u32, u32) {
        let f = 1u32 << level;
        (((self.width + f - 1) / f).max(1), ((self.height + f - 1) / f).max(1))
    }

    /// 显示坐标 → 源缓冲坐标。
    #[inline]
    fn map_src(&self, dx: u32, dy: u32) -> (u32, u32) {
        orient_src(self.orientation, dx, dy, self.src_w, self.src_h)
    }

    #[inline]
    fn px(pixels: &[u8], sx: u32, sy: u32, src_w: u32) -> &[u8] {
        let off = (sy as usize * src_w as usize + sx as usize) * 4;
        &pixels[off..off + 4]
    }

    /// 生成一块瓦片，返回（有效宽、有效高、BGRA 数据，尺寸恒为 TILE×TILE）。
    pub fn gen_tile(&self, key: TileKey) -> (u32, u32, Vec<u8>) {
        let (lw, lh) = self.dims_at(key.level);
        let x0 = key.tx * TILE;
        let y0 = key.ty * TILE;
        let tw = TILE.min(lw.saturating_sub(x0));
        let th = TILE.min(lh.saturating_sub(y0));

        let mut out = vec![0u8; (TILE * TILE * 4) as usize];
        if tw == 0 || th == 0 {
            return (tw, th, out);
        }
        let pixels = self.pixels.as_slice();
        let f = 1u32 << key.level;

        // 快路径：全分辨率 + 无方向变换，直接按行拷贝。
        if f == 1 && self.orientation <= 1 {
            for oy in 0..th {
                let dy = y0 + oy;
                let (sx0, sy) = self.map_src(x0, dy);
                let srow = (sy as usize * self.src_w as usize + sx0 as usize) * 4;
                let drow = (oy as usize * TILE as usize) * 4;
                let bytes = (tw as usize) * 4;
                out[drow..drow + bytes].copy_from_slice(&pixels[srow..srow + bytes]);
            }
            return (tw, th, out);
        }

        // 通用路径：盒式滤波，每轴最多取 4 个采样点。
        let taps = f.clamp(1, 4);
        let stepf = f / taps;
        for oy in 0..th {
            for ox in 0..tw {
                let bx = (x0 + ox) * f;
                let by = (y0 + oy) * f;
                let (mut r, mut g, mut b, mut a) = (0u32, 0u32, 0u32, 0u32);
                let mut n = 0u32;
                for ty in 0..taps {
                    let dy = (by + ty * stepf).min(self.height - 1);
                    for tx in 0..taps {
                        let dx = (bx + tx * stepf).min(self.width - 1);
                        let (sx, sy) = self.map_src(dx, dy);
                        let p = Self::px(pixels, sx, sy, self.src_w);
                        b += p[0] as u32;
                        g += p[1] as u32;
                        r += p[2] as u32;
                        a += p[3] as u32;
                        n += 1;
                    }
                }
                let o = ((oy as usize * TILE as usize) + ox as usize) * 4;
                out[o] = (b / n) as u8;
                out[o + 1] = (g / n) as u8;
                out[o + 2] = (r / n) as u8;
                out[o + 3] = (a / n) as u8;
            }
        }
        (tw, th, out)
    }
}

pub struct TileResult {
    pub key: TileKey,
    pub tw: u32,
    pub th: u32,
    pub data: Vec<u8>,
    pub gen_ms: f64,
}

/// 单线程瓦片生成器。请求去重，按到达顺序处理（视口内先请求中心块）。
pub struct TileWorker {
    tx: Option<Sender<TileKey>>,
    rx: Receiver<TileResult>,
    inflight: HashSet<TileKey>,
    doc: Arc<Doc>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl TileWorker {
    pub fn new(doc: Arc<Doc>) -> Self {
        let (jtx, jrx) = channel::<TileKey>();
        let (rtx, rrx) = channel::<TileResult>();
        let d = doc.clone();
        let handle = std::thread::Builder::new()
            .name("tile-gen".into())
            .spawn(move || {
                while let Ok(key) = jrx.recv() {
                    let t0 = std::time::Instant::now();
                    let (tw, th, data) = d.gen_tile(key);
                    let _ = rtx.send(TileResult {
                        key,
                        tw,
                        th,
                        data,
                        gen_ms: t0.elapsed().as_secs_f64() * 1000.0,
                    });
                }
            })
            .ok();
        Self { tx: Some(jtx), rx: rrx, inflight: HashSet::new(), doc, handle }
    }

    pub fn request(&mut self, key: TileKey) {
        if self.inflight.insert(key) {
            if let Some(tx) = &self.tx {
                let _ = tx.send(key);
            }
        }
    }

    pub fn poll(&mut self, budget: usize) -> Vec<TileResult> {
        let mut out = Vec::new();
        while out.len() < budget {
            match self.rx.try_recv() {
                Ok(r) => {
                    self.inflight.remove(&r.key);
                    out.push(r);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }
        out
    }

    pub fn inflight_count(&self) -> usize {
        self.inflight.len()
    }

    pub fn doc(&self) -> &Arc<Doc> {
        &self.doc
    }
}

impl Drop for TileWorker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
