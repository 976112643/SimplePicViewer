//! 编辑内核：裁切 / 旋转 / 翻转 / 改尺寸，以及「保存副本」用到的重采样与体积估算。
//!
//! 设计要点：
//! - 编辑是**非破坏性**的：原始解码像素（`base`）永不改动，所有操作记录成 `Op` 列表，
//!   当前画面由 `base + ops` 重放得到（撤销 = 弹出最后一个 op 再重放）。
//! - 撤销/重做只保存 op 列表，不复制大图，100MP 也不会成倍吃内存。
//! - 写盘一律走「保存副本 / 另存为」，本模块不提供覆盖原图的入口。
//! - 坐标系：`base` 已经是**显示方向**（EXIF 已经展平），所以 edit 里的坐标就是像素坐标。

use std::sync::Arc;

/// 一次编辑操作。坐标都是「施加该操作那一刻」的图像本地像素坐标。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    /// 顺时针 90°。
    RotateCw,
    /// 逆时针 90°。
    RotateCcw,
    FlipH,
    FlipV,
    /// 裁切：左上角 (x, y)，尺寸 (w, h)。
    Crop { x: u32, y: u32, w: u32, h: u32 },
    /// 重采样到固定尺寸。
    Resize { w: u32, h: u32, filter: Filter },
}

/// 重采样算法。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Lanczos3,
    CatmullRom,
    Nearest,
}

impl Filter {
    pub fn label(&self) -> &'static str {
        match self {
            Filter::Lanczos3 => "Lanczos3（最锐利，最慢）",
            Filter::CatmullRom => "CatmullRom（均衡）",
            Filter::Nearest => "Nearest（最快，硬边）",
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Filter::Lanczos3 => "lanczos3",
            Filter::CatmullRom => "catmullrom",
            Filter::Nearest => "nearest",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "nearest" => Filter::Nearest,
            "catmullrom" => Filter::CatmullRom,
            _ => Filter::Lanczos3,
        }
    }
}

/// 当前工作图像（BGRA8、显示方向、stride = w*4）。
#[derive(Clone)]
pub struct Work {
    pub w: u32,
    pub h: u32,
    pub pixels: Arc<Vec<u8>>,
}

impl Work {
    pub fn new(w: u32, h: u32, pixels: Vec<u8>) -> Self {
        Self { w, h, pixels: Arc::new(pixels) }
    }
}

/// 按顺序重放 op 列表。任何一步失败就返回上一步的结果（不会丢已完成的编辑）。
pub fn replay(base_w: u32, base_h: u32, base: &Arc<Vec<u8>>, ops: &[Op]) -> (Work, Option<String>) {
    let mut cur = Work { w: base_w, h: base_h, pixels: base.clone() };
    for (i, op) in ops.iter().enumerate() {
        match apply(&cur, *op) {
            Some(next) => cur = next,
            None => {
                return (
                    cur,
                    Some(format!("第 {} 步编辑无效，已回退到上一步", i + 1)),
                )
            }
        }
    }
    (cur, None)
}

fn apply(w: &Work, op: Op) -> Option<Work> {
    match op {
        Op::RotateCw => Some(rotate(w, true)),
        Op::RotateCcw => Some(rotate(w, false)),
        Op::FlipH => Some(flip_h(w)),
        Op::FlipV => Some(flip_v(w)),
        Op::Crop { x, y, w: cw, h: ch } => crop(w, x, y, cw, ch),
        Op::Resize { w: nw, h: nh, filter } => {
            if nw == 0 || nh == 0 {
                return None;
            }
            if nw == w.w && nh == w.h {
                return Some(w.clone());
            }
            let px = resample(&w.pixels, w.w, w.h, nw, nh, filter);
            Some(Work::new(nw, nh, px))
        }
    }
}

fn rotate(w: &Work, cw: bool) -> Work {
    let (sw, sh) = (w.w, w.h);
    let (dw, dh) = (sh, sw);
    let mut out = vec![0u8; (dw as usize) * (dh as usize) * 4];
    let src = &w.pixels;
    for dy in 0..dh {
        for dx in 0..dw {
            // 顺时针：(dx, dy) ← (dy, sh-1-dx) 的源点
            let (sx, sy) = if cw { (dy, sh - 1 - dx) } else { (sw - 1 - dy, dx) };
            let s = ((sy as usize * sw as usize) + sx as usize) * 4;
            let d = ((dy as usize * dw as usize) + dx as usize) * 4;
            out[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    Work::new(dw, dh, out)
}

fn flip_h(w: &Work) -> Work {
    let (sw, sh) = (w.w, w.h);
    let mut out = vec![0u8; (sw as usize) * (sh as usize) * 4];
    let src = &w.pixels;
    for y in 0..sh {
        let row = (y as usize * sw as usize) * 4;
        for x in 0..sw {
            let s = row + (x as usize) * 4;
            let d = row + ((sw - 1 - x) as usize) * 4;
            out[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    Work::new(sw, sh, out)
}

fn flip_v(w: &Work) -> Work {
    let (sw, sh) = (w.w, w.h);
    let mut out = vec![0u8; (sw as usize) * (sh as usize) * 4];
    let src = &w.pixels;
    let stride = (sw as usize) * 4;
    for y in 0..sh {
        let s = (y as usize) * stride;
        let d = ((sh - 1 - y) as usize) * stride;
        out[d..d + stride].copy_from_slice(&src[s..s + stride]);
    }
    Work::new(sw, sh, out)
}

fn crop(w: &Work, x: u32, y: u32, cw: u32, ch: u32) -> Option<Work> {
    if cw == 0 || ch == 0 || x >= w.w || y >= w.h {
        return None;
    }
    let cw = cw.min(w.w - x);
    let ch = ch.min(w.h - y);
    let src = &w.pixels;
    let dstride = (cw as usize) * 4;
    let sstride = (w.w as usize) * 4;
    let mut out = vec![0u8; dstride * ch as usize];
    for row in 0..ch as usize {
        let s = ((y as usize + row) * sstride) + (x as usize) * 4;
        let d = row * dstride;
        out[d..d + dstride].copy_from_slice(&src[s..s + dstride]);
    }
    Some(Work::new(cw, ch, out))
}

/// 分离式重采样：先横向再纵向，边缘按 clamp 处理。输出 BGRA8。
pub fn resample(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32, filter: Filter) -> Vec<u8> {
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return Vec::new();
    }
    if sw == dw && sh == dh {
        return src.to_vec();
    }
    if filter == Filter::Nearest {
        let mut out = vec![0u8; (dw as usize) * (dh as usize) * 4];
        for y in 0..dh as usize {
            let sy = (y as u64 * sh as u64 / dh as u64) as usize;
            for x in 0..dw as usize {
                let sx = (x as u64 * sw as u64 / dw as u64) as usize;
                let s = (sy * sw as usize + sx) * 4;
                let d = (y * dw as usize + x) * 4;
                out[d..d + 4].copy_from_slice(&src[s..s + 4]);
            }
        }
        return out;
    }

    let (radius, kern) = match filter {
        Filter::Lanczos3 => (3.0f32, lanczos3 as fn(f32) -> f32),
        _ => (2.0f32, catmull_rom as fn(f32) -> f32),
    };

    // 横向（按目标行分块并行）
    let mut tmp = vec![0f32; (dw as usize) * (sh as usize) * 4];
    let xmap = axis_map(sw, dw, radius, kern);
    let dw_us = dw as usize;
    let sw_us = sw as usize;
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 16);
    let rows_h = (sh as usize).div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for (ci, chunk) in tmp.chunks_mut(rows_h * dw_us * 4).enumerate() {
            let y0 = ci * rows_h;
            let src = &src[..];
            let xmap = &xmap;
            s.spawn(move || {
                for (local_y, row) in chunk.chunks_mut(dw_us * 4).enumerate() {
                    let srow = (y0 + local_y) * sw_us;
                    for x in 0..dw_us {
                        let (start, taps) = (&xmap.0[x], &xmap.1[x]);
                        let (mut b, mut g, mut r, mut a, mut ws) =
                            (0f32, 0f32, 0f32, 0f32, 0f32);
                        for (k, &wgt) in taps.iter().enumerate() {
                            let sx = (*start + k).min(sw_us - 1);
                            let p = (srow + sx) * 4;
                            b += src[p] as f32 * wgt;
                            g += src[p + 1] as f32 * wgt;
                            r += src[p + 2] as f32 * wgt;
                            a += src[p + 3] as f32 * wgt;
                            ws += wgt;
                        }
                        let ws = if ws.abs() < 1e-6 { 1.0 } else { ws };
                        let d = x * 4;
                        row[d] = b / ws;
                        row[d + 1] = g / ws;
                        row[d + 2] = r / ws;
                        row[d + 3] = a / ws;
                    }
                }
            });
        }
    });

    // 纵向（同样按目标行分块并行）
    let ymap = axis_map(sh, dh, radius, kern);
    let mut out = vec![0u8; (dw as usize) * (dh as usize) * 4];
    let rows_v = (dh as usize).div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for (ci, chunk) in out.chunks_mut(rows_v * dw_us * 4).enumerate() {
            let y0 = ci * rows_v;
            let tmp = &tmp[..];
            let ymap = &ymap;
            s.spawn(move || {
                for (local_y, row) in chunk.chunks_mut(dw_us * 4).enumerate() {
                    let y = y0 + local_y;
                    let (start, taps) = (&ymap.0[y], &ymap.1[y]);
                    for x in 0..dw_us {
                        let (mut b, mut g, mut r, mut a, mut ws) =
                            (0f32, 0f32, 0f32, 0f32, 0f32);
                        for (k, &wgt) in taps.iter().enumerate() {
                            let sy = (*start + k).min(sh as usize - 1);
                            let p = (sy * dw_us + x) * 4;
                            b += tmp[p] * wgt;
                            g += tmp[p + 1] * wgt;
                            r += tmp[p + 2] * wgt;
                            a += tmp[p + 3] * wgt;
                            ws += wgt;
                        }
                        let ws = if ws.abs() < 1e-6 { 1.0 } else { ws };
                        let d = x * 4;
                        row[d] = (b / ws).max(0.0).min(255.0) as u8;
                        row[d + 1] = (g / ws).max(0.0).min(255.0) as u8;
                        row[d + 2] = (r / ws).max(0.0).min(255.0) as u8;
                        row[d + 3] = (a / ws).max(0.0).min(255.0) as u8;
                    }
                }
            });
        }
    });
    out
}

fn lanczos3(x: f32) -> f32 {
    let x = x.abs();
    if x < 1e-6 {
        return 1.0;
    }
    if x >= 3.0 {
        return 0.0;
    }
    let px = std::f32::consts::PI * x;
    (px.sin() / px) * ((px / 3.0).sin() / (px / 3.0))
}

fn catmull_rom(x: f32) -> f32 {
    let x = x.abs();
    if x < 1.0 {
        1.5 * x * x * x - 2.5 * x * x + 1.0
    } else if x < 2.0 {
        -0.5 * x * x * x + 2.5 * x * x - 4.0 * x + 2.0
    } else {
        0.0
    }
}

/// 每个目标像素的（起始源索引，权重表）。缩小时按比例放宽核宽，避免走样。
fn axis_map(src: u32, dst: u32, radius: f32, kern: fn(f32) -> f32) -> (Vec<usize>, Vec<Vec<f32>>) {
    let scale = src as f32 / dst as f32;
    let support = radius * scale.max(1.0);
    let taps = (support.ceil() as usize) * 2 + 1;
    let mut starts = Vec::with_capacity(dst as usize);
    let mut weights = Vec::with_capacity(dst as usize);
    for i in 0..dst as usize {
        let center = (i as f32 + 0.5) * scale - 0.5;
        let first = (center - support).floor() as isize;
        let mut ws = Vec::with_capacity(taps);
        for k in 0..taps {
            let sx = first + k as isize;
            let d = (sx as f32 - center) / scale.max(1.0);
            ws.push(kern(d));
        }
        starts.push(first.max(0) as usize);
        weights.push(ws);
    }
    (starts, weights)
}

/// 体积预估（经验公式，界面标注「预估」）。quality 只对 JPEG 生效。
pub fn estimate_bytes(w: u32, h: u32, ext: &str, quality: u8) -> u64 {
    let px = w as f64 * h as f64;
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => {
            // 经验：q90 ≈ 0.35 B/px，q50 ≈ 0.12 B/px
            let q = (quality as f64 / 100.0).clamp(0.1, 1.0);
            let bpp = 0.03 + 0.55 * q.powf(2.2);
            (px * bpp) as u64
        }
        "png" => (px * 1.05) as u64,
        "bmp" => (px * 4.0) as u64 + 54,
        "tif" | "tiff" => (px * 3.0) as u64 + 1024,
        "gif" => (px * 0.45) as u64,
        "ico" => (px.min(256.0 * 256.0) * 4.0) as u64 + 64,
        "webp" => {
            // 有损（VP8）经验：q90 ≈ 0.18 B/px，q50 ≈ 0.06 B/px；q100 走无损（约 0.7 B/px）
            let q = quality.min(99) as f64 / 100.0;
            if quality >= 100 {
                (px * 0.70) as u64 + 64
            } else {
                (px * (0.02 + 0.30 * q.powf(2.4))) as u64 + 64
            }
        }
        _ => (px * 3.0) as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: u32, h: u32) -> Vec<u8> {
        let mut v = Vec::new();
        for y in 0..h {
            for x in 0..w {
                v.extend_from_slice(&[(x % 256) as u8, (y % 256) as u8, 7, 255]);
            }
        }
        v
    }

    #[test]
    fn rotate_twice_returns_original_dims() {
        let src = Arc::new(img(4, 2));
        let (a, _) = replay(4, 2, &src, &[Op::RotateCw]);
        assert_eq!((a.w, a.h), (2, 4));
        let (b, _) = replay(4, 2, &src, &[Op::RotateCw, Op::RotateCw]);
        assert_eq!((b.w, b.h), (4, 2));
    }

    #[test]
    fn crop_clamps_to_bounds() {
        let src = Arc::new(img(10, 10));
        let (w, e) = replay(10, 10, &src, &[Op::Crop { x: 8, y: 8, w: 5, h: 5 }]);
        assert!(e.is_none());
        assert_eq!((w.w, w.h), (2, 2));
    }

    #[test]
    fn resample_nearest_keeps_size_when_equal() {
        let s = img(8, 8);
        let out = resample(&s, 8, 8, 8, 8, Filter::Nearest);
        assert_eq!(out.len(), s.len());
        let out2 = resample(&s, 8, 8, 4, 4, Filter::Lanczos3);
        assert_eq!(out2.len(), 4 * 4 * 4);
    }
}
