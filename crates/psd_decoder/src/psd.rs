//! PSD / PSB 解析器（只读合成图）。
//!
//! 解析顺序（全部大端）：
//! 1. 文件头 26 字节：`8BPS`、version（1=PSD / 2=PSB）、通道数、高、宽、位深、颜色模式；
//! 2. 颜色模式数据段、图像资源段：直接跳过；
//! 3. 图层与蒙版信息段：PSD 长度 4 字节 / PSB 长度 8 字节，直接跳过（主视图用合成图）；
//! 4. 图像数据段：压缩方式 + 按通道平面排列的合成图像素。
//!
//! 支持：RGB/RGBA、灰度（+透明）、CMYK（+透明），8/16 位；原始、RLE、ZIP（无预测，整段
//! zlib 流）。不支持的模式/位深/压缩返回 `Unsupported`，损坏文件返回 `Decode`，超出尺寸/
//! 内存上限返回 `TooLarge`；解码全程使用流式读取，不把整份文件读进内存。

use std::io::{Read, Seek, SeekFrom};

use plugin_api::{IV_ERR_DECODE, IV_ERR_IO, IV_ERR_TOO_LARGE, IV_ERR_UNSUPPORTED};

/// 单边最大像素；PSD 规范上限 30000，PSB 理论上更大，这里统一卡在 30000 防止异常文件。
pub const MAX_SIDE: u32 = 30_000;
/// 单图最大像素数（100 MP，输出 BGRA 约 400 MB）；超过按 `TooLarge` 拒绝。
pub const MAX_PIXELS: u64 = 100_000_000;
/// RLE 行字节数表上限，防止畸形通道数/高度造成大分配。
const MAX_RLE_TABLE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PsdError {
    Io,
    Unsupported,
    Decode,
    TooLarge,
}

impl PsdError {
    pub fn code(self) -> i32 {
        match self {
            PsdError::Io => IV_ERR_IO,
            PsdError::Unsupported => IV_ERR_UNSUPPORTED,
            PsdError::Decode => IV_ERR_DECODE,
            PsdError::TooLarge => IV_ERR_TOO_LARGE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColorMode {
    Gray,
    Rgb,
    Cmyk,
}

impl ColorMode {
    fn from_psd(code: u16) -> Result<Self, PsdError> {
        match code {
            1 => Ok(ColorMode::Gray),
            3 => Ok(ColorMode::Rgb),
            4 => Ok(ColorMode::Cmyk),
            // 位图、索引色、多通道、双色调、Lab 等暂不支持
            _ => Err(PsdError::Unsupported),
        }
    }

    fn base_channels(self) -> usize {
        match self {
            ColorMode::Gray => 1,
            ColorMode::Rgb => 3,
            ColorMode::Cmyk => 4,
        }
    }
}

fn read_exact<R: Read>(r: &mut R, buf: &mut [u8]) -> Result<(), PsdError> {
    let mut off = 0usize;
    while off < buf.len() {
        match r.read(&mut buf[off..]) {
            Ok(0) => return Err(PsdError::Decode),
            Ok(n) => off += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(PsdError::Decode),
        }
    }
    Ok(())
}

fn read_u16<R: Read>(r: &mut R) -> Result<u16, PsdError> {
    let mut b = [0u8; 2];
    read_exact(r, &mut b)?;
    Ok(u16::from_be_bytes(b))
}

fn read_u32<R: Read>(r: &mut R) -> Result<u32, PsdError> {
    let mut b = [0u8; 4];
    read_exact(r, &mut b)?;
    Ok(u32::from_be_bytes(b))
}

fn read_u64<R: Read>(r: &mut R) -> Result<u64, PsdError> {
    let mut b = [0u8; 8];
    read_exact(r, &mut b)?;
    Ok(u64::from_be_bytes(b))
}

fn skip<R: Read + Seek>(r: &mut R, n: u64, file_len: u64) -> Result<(), PsdError> {
    let pos = r.stream_position().map_err(|_| PsdError::Io)?;
    let end = pos.checked_add(n).ok_or(PsdError::Decode)?;
    if end > file_len {
        return Err(PsdError::Decode);
    }
    r.seek(SeekFrom::Start(end)).map_err(|_| PsdError::Io)?;
    Ok(())
}

/// 解析并解码合成图。输入必须支持 `Read + Seek`，`file_len` 为文件总字节数。
pub fn decode_reader<R: Read + Seek>(
    mut r: R,
    file_len: u64,
) -> Result<(u32, u32, Vec<u8>), PsdError> {
    // ---- 1. 文件头 ----
    let mut hdr = [0u8; 26];
    read_exact(&mut r, &mut hdr)?;
    if &hdr[0..4] != b"8BPS" {
        return Err(PsdError::Decode);
    }
    let version = u16::from_be_bytes([hdr[4], hdr[5]]);
    if version != 1 && version != 2 {
        return Err(PsdError::Unsupported);
    }
    let channels = u16::from_be_bytes([hdr[12], hdr[13]]) as usize;
    let height = u32::from_be_bytes([hdr[14], hdr[15], hdr[16], hdr[17]]);
    let width = u32::from_be_bytes([hdr[18], hdr[19], hdr[20], hdr[21]]);
    let depth = u16::from_be_bytes([hdr[22], hdr[23]]);
    let mode_code = u16::from_be_bytes([hdr[24], hdr[25]]);

    if width == 0 || height == 0 || channels == 0 || channels > 56 {
        return Err(PsdError::Decode);
    }
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(PsdError::TooLarge);
    }
    let total_pixels = (width as u64).checked_mul(height as u64).ok_or(PsdError::TooLarge)?;
    if total_pixels > MAX_PIXELS {
        return Err(PsdError::TooLarge);
    }
    if depth != 8 && depth != 16 {
        return Err(PsdError::Unsupported);
    }
    let mode = ColorMode::from_psd(mode_code)?;
    if channels < mode.base_channels() {
        return Err(PsdError::Decode);
    }
    let has_alpha = channels > mode.base_channels();
    let bps = (depth / 8) as usize;
    let width_usize = width as usize;
    let height_usize = height as usize;
    let row_bytes = width_usize.checked_mul(bps).ok_or(PsdError::TooLarge)?;

    // ---- 2. 颜色模式数据段 / 图像资源段 ----
    let color_len = read_u32(&mut r)? as u64;
    skip(&mut r, color_len, file_len)?;
    let resources_len = read_u32(&mut r)? as u64;
    skip(&mut r, resources_len, file_len)?;

    // ---- 3. 图层与蒙版信息段（跳过，使用合并合成图）----
    let layer_len = if version == 2 {
        read_u64(&mut r)?
    } else {
        read_u32(&mut r)? as u64
    };
    skip(&mut r, layer_len, file_len)?;

    // ---- 4. 图像数据段 ----
    let compression = read_u16(&mut r)?;

    // 输出 BGRA8，先把 alpha 预置为不透明；有透明通道时再覆盖。
    let out_len = (total_pixels as usize).checked_mul(4).ok_or(PsdError::TooLarge)?;
    let mut out: Vec<u8> = Vec::new();
    out.try_reserve_exact(out_len).map_err(|_| PsdError::TooLarge)?;
    out.resize(out_len, 0);
    for px in out.chunks_exact_mut(4) {
        px[3] = 255;
    }
    let mut k_plane: Vec<u8> = if mode == ColorMode::Cmyk {
        let mut v: Vec<u8> = Vec::new();
        v.try_reserve_exact(total_pixels as usize).map_err(|_| PsdError::TooLarge)?;
        v.resize(total_pixels as usize, 0);
        v
    } else {
        Vec::new()
    };

    match compression {
        0 => {
            decode_planar(
                &mut r,
                version,
                mode,
                depth,
                width_usize,
                height_usize,
                channels,
                has_alpha,
                row_bytes,
                &mut out,
                &mut k_plane,
            )?;
        }
        1 => {
            decode_rle(
                &mut r,
                file_len,
                version,
                mode,
                depth,
                width_usize,
                height_usize,
                channels,
                has_alpha,
                row_bytes,
                &mut out,
                &mut k_plane,
            )?;
        }
        2 => {
            // ZIP（无预测）：整段通道平面数据是一个 zlib 流。
            let mut dec = flate2::read::ZlibDecoder::new(&mut r);
            decode_planar(
                &mut dec,
                version,
                mode,
                depth,
                width_usize,
                height_usize,
                channels,
                has_alpha,
                row_bytes,
                &mut out,
                &mut k_plane,
            )?;
        }
        3 => return Err(PsdError::Unsupported),
        _ => return Err(PsdError::Unsupported),
    }

    if mode == ColorMode::Cmyk {
        // Photoshop 的 CMYK 通道为反相值（0=100% 油墨，255=0% 油墨）。
        // 用存储值直接做简单转换：R = C*K/255、G = M*K/255、B = Y*K/255。
        for (idx, px) in out.chunks_exact_mut(4).enumerate() {
            let k = k_plane[idx] as u32;
            let c = px[0] as u32; // 暂存在 B 槽的 C
            let m = px[1] as u32; // 暂存在 G 槽的 M
            let y = px[2] as u32; // 暂存在 R 槽的 Y
            px[0] = ((y * k + 127) / 255) as u8; // B = Y*K
            px[1] = ((m * k + 127) / 255) as u8; // G = M*K
            px[2] = ((c * k + 127) / 255) as u8; // R = C*K
        }
    }

    Ok((width, height, out))
}

#[allow(clippy::too_many_arguments)]
fn decode_planar<R: Read>(
    r: &mut R,
    _version: u16,
    mode: ColorMode,
    depth: u16,
    width: usize,
    height: usize,
    channels: usize,
    _has_alpha: bool,
    row_bytes: usize,
    out: &mut [u8],
    k_plane: &mut [u8],
) -> Result<(), PsdError> {
    let mut row = vec![0u8; row_bytes];
    for ch in 0..channels {
        for y in 0..height {
            read_exact(r, &mut row)?;
            process_row(mode, depth, ch, width, &row, y, out, k_plane);
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn decode_rle<R: Read + Seek>(
    r: &mut R,
    file_len: u64,
    version: u16,
    mode: ColorMode,
    depth: u16,
    width: usize,
    height: usize,
    channels: usize,
    has_alpha: bool,
    row_bytes: usize,
    out: &mut [u8],
    k_plane: &mut [u8],
) -> Result<(), PsdError> {
    let count_size = if version == 2 { 4usize } else { 2usize };
    let total_rows = channels.checked_mul(height).ok_or(PsdError::Decode)?;
    let table_bytes = total_rows.checked_mul(count_size).ok_or(PsdError::TooLarge)?;
    if table_bytes as u64 > MAX_RLE_TABLE_BYTES {
        return Err(PsdError::TooLarge);
    }

    let mut tbl = vec![0u8; table_bytes];
    read_exact(r, &mut tbl)?;
    let mut counts: Vec<u32> = Vec::new();
    counts.try_reserve_exact(total_rows).map_err(|_| PsdError::TooLarge)?;
    if count_size == 4 {
        for chunk in tbl.chunks_exact(4) {
            counts.push(u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
    } else {
        for chunk in tbl.chunks_exact(2) {
            counts.push(u16::from_be_bytes([chunk[0], chunk[1]]) as u32);
        }
    }

    // PackBits 行压缩最坏情况约为原行字节数 + 1/128；放宽到 2 倍 + 64，防止异常大计数。
    let max_count = row_bytes.saturating_mul(2).saturating_add(64);
    let mut total_compressed: u64 = 0;
    for &c in &counts {
        let c = c as usize;
        if c == 0 || c > max_count {
            return Err(PsdError::Decode);
        }
        total_compressed = total_compressed.checked_add(c as u64).ok_or(PsdError::Decode)?;
    }
    let pos = r.stream_position().map_err(|_| PsdError::Io)?;
    if total_compressed > file_len.saturating_sub(pos) {
        return Err(PsdError::Decode);
    }

    let mut comp: Vec<u8> = Vec::new();
    comp.try_reserve_exact(max_count).map_err(|_| PsdError::TooLarge)?;
    let mut row = vec![0u8; row_bytes];
    let alpha_idx = mode.base_channels();
    let meaningful_limit = if has_alpha { alpha_idx + 1 } else { alpha_idx };

    for ch in 0..channels {
        let row_start = ch.checked_mul(height).ok_or(PsdError::Decode)?;
        for y in 0..height {
            let count = counts[row_start + y] as usize;
            comp.resize(count, 0);
            read_exact(r, &mut comp[..count])?;
            if ch >= meaningful_limit {
                // 多余通道（专色等）只需消耗数据，不参与输出。
                continue;
            }
            unpack_bits(&comp[..count], &mut row)?;
            process_row(mode, depth, ch, width, &row, y, out, k_plane);
        }
    }
    Ok(())
}

fn unpack_bits(src: &[u8], dst: &mut [u8]) -> Result<(), PsdError> {
    let mut si = 0usize;
    let mut di = 0usize;
    while di < dst.len() {
        if si >= src.len() {
            return Err(PsdError::Decode);
        }
        let n = src[si] as i8;
        si += 1;
        if n >= 0 {
            let count = n as usize + 1;
            if si.checked_add(count).map(|v| v > src.len()).unwrap_or(true)
                || di.checked_add(count).map(|v| v > dst.len()).unwrap_or(true)
            {
                return Err(PsdError::Decode);
            }
            dst[di..di + count].copy_from_slice(&src[si..si + count]);
            si += count;
            di += count;
        } else if n != -128 {
            let count = (1 - n as i32) as usize;
            if si >= src.len() || di.checked_add(count).map(|v| v > dst.len()).unwrap_or(true)
            {
                return Err(PsdError::Decode);
            }
            let v = src[si];
            si += 1;
            dst[di..di + count].fill(v);
            di += count;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn process_row(
    mode: ColorMode,
    depth: u16,
    ch: usize,
    width: usize,
    row: &[u8],
    y: usize,
    out: &mut [u8],
    k_plane: &mut [u8],
) {
    let bps = (depth / 8) as usize;
    let alpha_idx = mode.base_channels();
    let row_base = y * width;
    for x in 0..width {
        let off = x * bps;
        let v = if bps == 1 {
            row[off]
        } else {
            let s = ((row[off] as u32) << 8) | row[off + 1] as u32;
            ((s * 255 + 32_767) / 65_535) as u8
        };
        let idx = row_base + x;
        let d = idx * 4;
        match mode {
            ColorMode::Rgb => match ch {
                0 => out[d + 2] = v, // R
                1 => out[d + 1] = v, // G
                2 => out[d] = v,     // B
                _ => {}
            },
            ColorMode::Gray => {
                if ch == 0 {
                    out[d] = v;
                    out[d + 1] = v;
                    out[d + 2] = v;
                }
            }
            ColorMode::Cmyk => match ch {
                0 => out[d] = v,     // 暂存 C -> B 槽
                1 => out[d + 1] = v, // 暂存 M -> G 槽
                2 => out[d + 2] = v, // 暂存 Y -> R 槽
                3 => k_plane[idx] = v,
                _ => {}
            },
        }
        if ch == alpha_idx {
            out[d + 3] = v;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn push_u16(v: &mut Vec<u8>, x: u16) {
        v.extend_from_slice(&x.to_be_bytes());
    }
    fn push_u32(v: &mut Vec<u8>, x: u32) {
        v.extend_from_slice(&x.to_be_bytes());
    }
    fn push_u64(v: &mut Vec<u8>, x: u64) {
        v.extend_from_slice(&x.to_be_bytes());
    }

    fn packbits_literal(row: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < row.len() {
            let n = (row.len() - i).min(128);
            out.push((n - 1) as u8);
            out.extend_from_slice(&row[i..i + n]);
            i += n;
        }
        out
    }

    struct Sample {
        version: u16,
        width: u32,
        height: u32,
        channels: u16,
        depth: u16,
        mode: u16,
        compression: u16,
        layer_section: Vec<u8>,
        planes: Vec<Vec<u8>>,
    }

    fn build_file(s: &Sample) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend_from_slice(b"8BPS");
        push_u16(&mut f, s.version);
        f.extend_from_slice(&[0u8; 6]);
        push_u16(&mut f, s.channels);
        push_u32(&mut f, s.height);
        push_u32(&mut f, s.width);
        push_u16(&mut f, s.depth);
        push_u16(&mut f, s.mode);
        // 颜色模式数据、图像资源
        push_u32(&mut f, 0);
        push_u32(&mut f, 0);
        // 图层与蒙版信息
        if s.version == 2 {
            push_u64(&mut f, s.layer_section.len() as u64);
        } else {
            push_u32(&mut f, s.layer_section.len() as u32);
        }
        f.extend_from_slice(&s.layer_section);
        push_u16(&mut f, s.compression);
        match s.compression {
            0 => {
                for p in &s.planes {
                    f.extend_from_slice(p);
                }
            }
            1 => {
                let row_bytes = (s.width as usize) * ((s.depth / 8) as usize);
                let rows: Vec<Vec<u8>> = s
                    .planes
                    .iter()
                    .flat_map(|p| p.chunks(row_bytes).map(packbits_literal))
                    .collect();
                for row in &rows {
                    if s.version == 2 {
                        push_u32(&mut f, row.len() as u32);
                    } else {
                        push_u16(&mut f, row.len() as u16);
                    }
                }
                for row in &rows {
                    f.extend_from_slice(row);
                }
            }
            2 => {
                let mut all = Vec::new();
                for p in &s.planes {
                    all.extend_from_slice(p);
                }
                let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
                enc.write_all(&all).unwrap();
                f.extend_from_slice(&enc.finish().unwrap());
            }
            _ => {}
        }
        f
    }

    fn decode_sample(s: &Sample) -> Result<(u32, u32, Vec<u8>), PsdError> {
        let f = build_file(s);
        let len = f.len() as u64;
        decode_reader(std::io::Cursor::new(f), len)
    }

    #[test]
    fn rgb8_raw_keeps_orientation_and_bgr_order() {
        // 2×2：红、绿 / 蓝、白
        let r = vec![255, 0, 0, 255];
        let g = vec![0, 255, 0, 255];
        let b = vec![0, 0, 255, 255];
        let s = Sample {
            version: 1,
            width: 2,
            height: 2,
            channels: 3,
            depth: 8,
            mode: 3,
            compression: 0,
            layer_section: Vec::new(),
            planes: vec![r, g, b],
        };
        let (w, h, px) = decode_sample(&s).unwrap();
        assert_eq!((w, h), (2, 2));
        // BGRA: 红(0,0,255,255) 绿(0,255,0,255) 蓝(255,0,0,255) 白
        assert_eq!(&px[0..4], &[0, 0, 255, 255]);
        assert_eq!(&px[4..8], &[0, 255, 0, 255]);
        assert_eq!(&px[8..12], &[255, 0, 0, 255]);
        assert_eq!(&px[12..16], &[255, 255, 255, 255]);
    }

    #[test]
    fn rgba8_rle_skips_layers_and_preserves_alpha() {
        // 2×2 RGBA，图层段非空（应被跳过），RLE 压缩。
        let r = vec![10, 20, 30, 40];
        let g = vec![50, 60, 70, 80];
        let b = vec![90, 100, 110, 120];
        let a = vec![255, 128, 0, 64];
        let s = Sample {
            version: 1,
            width: 2,
            height: 2,
            channels: 4,
            depth: 8,
            mode: 3,
            compression: 1,
            layer_section: vec![0xAA; 37], // 非 4 字节对齐也无所谓，解析器只按长度跳过
            planes: vec![r, g, b, a],
        };
        let (_, _, px) = decode_sample(&s).unwrap();
        assert_eq!(&px[0..4], &[90, 50, 10, 255]);
        assert_eq!(&px[4..8], &[100, 60, 20, 128]);
        assert_eq!(&px[8..12], &[110, 70, 30, 0]);
        assert_eq!(&px[12..16], &[120, 80, 40, 64]);
    }

    #[test]
    fn psb_rle_uses_4byte_row_counts() {
        let w = 130u32; // 跨 128 字节 PackBits 块
        let h = 3u32;
        let mut r = Vec::new();
        let mut g = Vec::new();
        let mut b = Vec::new();
        for y in 0..h {
            for x in 0..w {
                r.push(((x + y) % 256) as u8);
                g.push(((x * 2) % 256) as u8);
                b.push((y * 50 + 7) as u8);
            }
        }
        let s = Sample {
            version: 2,
            width: w,
            height: h,
            channels: 3,
            depth: 8,
            mode: 3,
            compression: 1,
            layer_section: vec![1, 2, 3, 4, 5, 6, 7, 8, 9],
            planes: vec![r.clone(), g.clone(), b.clone()],
        };
        let (ow, oh, px) = decode_sample(&s).unwrap();
        assert_eq!((ow, oh), (w, h));
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                let d = i * 4;
                assert_eq!(px[d], b[i]);
                assert_eq!(px[d + 1], g[i]);
                assert_eq!(px[d + 2], r[i]);
                assert_eq!(px[d + 3], 255);
            }
        }
    }

    #[test]
    fn rgb16_raw_scales_to_8bit() {
        let r = [0x00u8, 0x00, 0xFF, 0xFF, 0x80, 0x80];
        let g = [0xFF, 0xFF, 0x00, 0x00, 0x40, 0x00];
        let b = [0x00, 0x00, 0xFF, 0xFF, 0xC0, 0x00];
        let s = Sample {
            version: 1,
            width: 3,
            height: 1,
            channels: 3,
            depth: 16,
            mode: 3,
            compression: 0,
            layer_section: Vec::new(),
            planes: vec![r.to_vec(), g.to_vec(), b.to_vec()],
        };
        let (_, _, px) = decode_sample(&s).unwrap();
        // px0: R=0,G=255,B=0 -> BGRA [0,255,0,255]
        assert_eq!(&px[0..4], &[0, 255, 0, 255]);
        // px1: R=255,G=0,B=255 -> [255,0,255,255]
        assert_eq!(&px[4..8], &[255, 0, 255, 255]);
        // px2: R=128,G=64,B=0xC000→191
        assert_eq!(&px[8..12], &[191, 64, 128, 255]);
    }

    #[test]
    fn gray8_with_alpha_and_cmyk_convert() {
        let s = Sample {
            version: 1,
            width: 2,
            height: 1,
            channels: 2,
            depth: 8,
            mode: 1,
            compression: 0,
            layer_section: Vec::new(),
            planes: vec![vec![10, 200], vec![128, 255]],
        };
        let (_, _, px) = decode_sample(&s).unwrap();
        assert_eq!(&px[0..4], &[10, 10, 10, 128]);
        assert_eq!(&px[4..8], &[200, 200, 200, 255]);

        // CMYK：C=0(100%) M=255(0%) Y=255(0%) K=255(0%) -> 青色 (0,255,255)
        let s = Sample {
            version: 1,
            width: 2,
            height: 1,
            channels: 4,
            depth: 8,
            mode: 4,
            compression: 0,
            layer_section: Vec::new(),
            planes: vec![vec![0, 255], vec![255, 255], vec![255, 0], vec![255, 255]],
        };
        let (_, _, px) = decode_sample(&s).unwrap();
        // px0 -> BGRA [255,255,0,255]
        assert_eq!(&px[0..4], &[255, 255, 0, 255]);
        // px1: C=255,M=255,Y=0,K=255 -> 黄色 (255,255,0) -> BGRA [0,255,255,255]
        assert_eq!(&px[4..8], &[0, 255, 255, 255]);
    }

    #[test]
    fn zip_without_prediction_decodes() {
        let r = vec![1, 2, 3, 4];
        let g = vec![5, 6, 7, 8];
        let b = vec![9, 10, 11, 12];
        let s = Sample {
            version: 1,
            width: 2,
            height: 2,
            channels: 3,
            depth: 8,
            mode: 3,
            compression: 2,
            layer_section: Vec::new(),
            planes: vec![r, g, b],
        };
        let (_, _, px) = decode_sample(&s).unwrap();
        assert_eq!(&px[0..4], &[9, 5, 1, 255]);
        assert_eq!(&px[12..16], &[12, 8, 4, 255]);
    }

    #[test]
    fn rejects_unsupported_and_damaged_inputs() {
        let base = |w: u32, h: u32, depth: u16, mode: u16, compression: u16| Sample {
            version: 1,
            width: w,
            height: h,
            channels: 3,
            depth,
            mode,
            compression,
            layer_section: Vec::new(),
            planes: vec![vec![0; (w as usize) * (h as usize) * (depth as usize / 8)]; 3],
        };
        assert_eq!(decode_sample(&base(2, 2, 32, 3, 0)), Err(PsdError::Unsupported));
        assert_eq!(decode_sample(&base(2, 2, 8, 9, 0)), Err(PsdError::Unsupported));
        assert_eq!(decode_sample(&base(2, 2, 8, 3, 3)), Err(PsdError::Unsupported));

        // 超限文件只构造文件头，尺寸校验应发生在读取像素之前。
        let header_only = |w: u32, h: u32| {
            let mut f = Vec::new();
            f.extend_from_slice(b"8BPS");
            push_u16(&mut f, 1);
            f.extend_from_slice(&[0u8; 6]);
            push_u16(&mut f, 3);
            push_u32(&mut f, h);
            push_u32(&mut f, w);
            push_u16(&mut f, 8);
            push_u16(&mut f, 3);
            push_u32(&mut f, 0);
            push_u32(&mut f, 0);
            push_u32(&mut f, 0);
            push_u16(&mut f, 0);
            f
        };
        for (w, h) in [(30_001u32, 1u32), (20_000, 20_000)] {
            let f = header_only(w, h);
            let len = f.len() as u64;
            assert_eq!(
                decode_reader(std::io::Cursor::new(f), len),
                Err(PsdError::TooLarge)
            );
        }

        // 截断文件
        let good = build_file(&base(2, 2, 8, 3, 1));
        let len = good.len() as u64;
        assert_eq!(decode_reader(std::io::Cursor::new(good[..good.len() - 3].to_vec()), len), Err(PsdError::Decode));
        // 签名错误
        let mut bad = build_file(&base(2, 2, 8, 3, 0));
        bad[0] = b'X';
        let len = bad.len() as u64;
        assert_eq!(decode_reader(std::io::Cursor::new(bad), len), Err(PsdError::Decode));
    }
}