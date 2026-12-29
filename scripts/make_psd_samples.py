#!/usr/bin/env python3
"""生成 PSD / PSB 测试样本（仅用标准库）。

用法：
    python scripts/make_psd_samples.py [输出目录，默认 testdata/psd]

生成：
    single_rgb.psd        384×256 8 位 RGB，单图层，Raw 压缩，四象限色块用于校验方向/BGR 顺序
    multilayer_rgba.psd   320×240 8 位 RGBA，两层（半透明圆形 + 矩形），RLE 压缩
    large_psb.psb         6000×4000 8 位 RGB，PSB（version 2），RLE 压缩，12 个色块（较大尺寸/PSB）
    gray8.psd             160×120 8 位灰度 + 透明，Raw 压缩
    cmyk8.psd             160×120 8 位 CMYK，Raw 压缩
    rgb16.psd             160×120 16 位 RGB，Raw 压缩
"""

from __future__ import annotations

import math
import struct
import sys
from pathlib import Path


def be16(v: int) -> bytes:
    return struct.pack(">H", v)


def be32(v: int) -> bytes:
    return struct.pack(">I", v)


def be64(v: int) -> bytes:
    return struct.pack(">Q", v)


def packbits(row: bytes) -> bytes:
    """PSD RLE 行编码（PackBits，支持重复段与字面量段）。"""
    out = bytearray()
    n = len(row)
    i = 0
    while i < n:
        # 检查当前位置开始的重复段长度
        j = i + 1
        while j < n and row[j] == row[i] and j - i < 128:
            j += 1
        run = j - i
        if run >= 3:
            out.append((1 - run) & 0xFF)
            out.append(row[i])
            i = j
            continue
        start = i
        i += 1
        while i < n and i - start < 128:
            j = i + 1
            while j < n and row[j] == row[i] and j - i < 128:
                j += 1
            if j - i >= 3:
                break
            i += 1
        lit = row[start:i]
        out.append(len(lit) - 1)
        out.extend(lit)
    return bytes(out)


def image_data(planes: list[bytes], width: int, height: int, depth: int,
               compression: int, version: int) -> bytes:
    """生成图像数据段（压缩方式 2 字节 + 合成图像素）。planes 每项是单个通道的完整字节串。"""
    bps = depth // 8
    row_bytes = width * bps
    out = bytearray(be16(compression))
    if compression == 0:
        for p in planes:
            assert len(p) == width * height * bps
            out.extend(p)
    elif compression == 1:
        rows: list[bytes] = []
        for p in planes:
            assert len(p) == row_bytes * height
            for y in range(height):
                rows.append(packbits(p[y * row_bytes:(y + 1) * row_bytes]))
        fmt = be32 if version == 2 else be16
        for r in rows:
            out.extend(fmt(len(r)))
        for r in rows:
            out.extend(r)
    else:
        raise ValueError(compression)
    return bytes(out)


def layer_record(name: str, top: int, left: int, bottom: int, right: int,
                 channel_ids: list[int], channel_lengths: list[int],
                 opacity: int = 255, blend: bytes = b"norm") -> bytes:
    b = bytearray()
    b.extend(struct.pack(">iiii", top, left, bottom, right))
    b.extend(be16(len(channel_ids)))
    for cid, clen in zip(channel_ids, channel_lengths):
        b.extend(struct.pack(">h", cid))
        b.extend(be32(clen))
    b.extend(b"8BIM")
    b.extend(blend)
    b.append(opacity)
    b.append(0)      # clipping
    b.append(0)      # flags
    b.append(0)      # filler
    extra = bytearray()
    extra.extend(be32(0))  # mask data length
    extra.extend(be32(0))  # blending ranges length
    nm = name.encode("ascii", "replace")[:255]
    pascal = bytes([len(nm)]) + nm
    while len(pascal) % 4 != 0:
        pascal += b"\x00"
    extra.extend(pascal)
    b.extend(be32(len(extra)))
    b.extend(extra)
    return bytes(b)


def build_layer_section(layers: list[dict]) -> bytes:
    """构造 Layer and Mask Information 段内容（不含外层长度字段）。

    layers: [{"name", "top", "left", "bottom", "right", "channels": [(id, bytes_raw)]}]
    """
    records = []
    channel_data = []
    for layer in layers:
        top, left, bottom, right = layer["top"], layer["left"], layer["bottom"], layer["right"]
        w = right - left
        h = bottom - top
        cids = []
        clens = []
        datas = []
        for cid, raw in layer["channels"]:
            assert len(raw) == w * h
            cids.append(cid)
            clens.append(2 + len(raw))
            datas.append(be16(0) + raw)  # 每通道：压缩方式 Raw + 像素
        records.append(layer_record(layer["name"], top, left, bottom, right, cids, clens))
        channel_data.extend(datas)
    layer_info = bytearray(struct.pack(">h", len(layers)))
    for r in records:
        layer_info.extend(r)
    for d in channel_data:
        layer_info.extend(d)
    body = bytearray()
    body.extend(be32(len(layer_info)))
    body.extend(layer_info)
    body.extend(be32(0))  # global layer mask info length = 0
    return bytes(body)


def psd_file(width: int, height: int, channels: int, depth: int, mode: int,
             planes: list[bytes], compression: int = 0, version: int = 1,
             layer_section: bytes = b"") -> bytes:
    f = bytearray()
    f.extend(b"8BPS")
    f.extend(be16(version))
    f.extend(b"\x00" * 6)
    f.extend(be16(channels))
    f.extend(be32(height))
    f.extend(be32(width))
    f.extend(be16(depth))
    f.extend(be16(mode))
    f.extend(be32(0))  # color mode data length
    f.extend(be32(0))  # image resources length
    outer_len = len(layer_section)
    if version == 2:
        f.extend(be64(outer_len))
    else:
        f.extend(be32(outer_len))
    f.extend(layer_section)
    f.extend(image_data(planes, width, height, depth, compression, version))
    return bytes(f)


def channel_bytes(width: int, height: int, fn, depth: int = 8) -> bytes:
    """按像素函数生成一个通道的字节串；fn(x, y) -> 0..255 或 0..65535。"""
    out = bytearray()
    if depth == 8:
        for y in range(height):
            for x in range(width):
                out.append(fn(x, y) & 0xFF)
    else:
        for y in range(height):
            for x in range(width):
                out.extend(be16(fn(x, y) & 0xFFFF))
    return bytes(out)


def rgba_quadrants(width: int, height: int) -> tuple[bytes, bytes, bytes]:
    """四象限色块：左上红、右上绿、左下蓝、右下黄。"""
    def color(x: int, y: int):
        if y < height // 2:
            return (230, 50, 50) if x < width // 2 else (50, 190, 90)
        return (50, 100, 230) if x < width // 2 else (245, 205, 50)

    r = bytearray()
    g = bytearray()
    b = bytearray()
    for y in range(height):
        for x in range(width):
            c = color(x, y)
            r.append(c[0])
            g.append(c[1])
            b.append(c[2])
    return bytes(r), bytes(g), bytes(b)


def make_single_rgb(out: Path) -> None:
    w, h = 384, 256
    r, g, b = rgba_quadrants(w, h)
    # 单图层（RGB 合成图，图层带 alpha 255）
    a = bytes([255]) * (w * h)
    layer_section = build_layer_section([{
        "name": "Background",
        "top": 0, "left": 0, "bottom": h, "right": w,
        "channels": [(0, r), (1, g), (2, b), (-1, a)],
    }])
    data = psd_file(w, h, 3, 8, 3, [r, g, b], compression=0, version=1, layer_section=layer_section)
    (out / "single_rgb.psd").write_bytes(data)


def make_multilayer_rgba(out: Path) -> None:
    w, h = 320, 240

    def render_layer(layer: dict):
        lw = layer["right"] - layer["left"]
        lh = layer["bottom"] - layer["top"]
        r = bytearray(lw * lh)
        g = bytearray(lw * lh)
        b = bytearray(lw * lh)
        a = bytearray(lw * lh)
        for yy in range(lh):
            for xx in range(lw):
                idx = yy * lw + xx
                gx = layer["left"] + xx
                gy = layer["top"] + yy
                col, alpha = layer["pixel"](gx, gy)
                r[idx] = col[0]
                g[idx] = col[1]
                b[idx] = col[2]
                a[idx] = alpha
        return bytes(r), bytes(g), bytes(b), bytes(a)

    layers = [
        {
            "name": "Red Circle",
            "top": 20, "left": 20, "bottom": 160, "right": 160,
            "pixel": lambda x, y: ((230, 50, 50), 170)
            if (x - 90) ** 2 + (y - 90) ** 2 <= 68 ** 2 else ((0, 0, 0), 0),
        },
        {
            "name": "Blue Box",
            "top": 70, "left": 120, "bottom": 220, "right": 300,
            "pixel": lambda x, y: ((40, 110, 230), 190)
            if 120 <= x < 300 and 70 <= y < 220 else ((0, 0, 0), 0),
        },
    ]

    # 合成图：透明底 + 半透明图层按普通 alpha 合成
    comp_r = [0] * (w * h)
    comp_g = [0] * (w * h)
    comp_b = [0] * (w * h)
    comp_a = [0] * (w * h)
    rendered = [render_layer(l) for l in layers]
    for layer, (r, g, b, a) in zip(layers, rendered):
        top, left, right, bottom = layer["top"], layer["left"], layer["right"], layer["bottom"]
        lw = right - left
        for yy in range(bottom - top):
            for xx in range(lw):
                si = yy * lw + xx
                sa = a[si]
                if sa == 0:
                    continue
                di = (top + yy) * w + (left + xx)
                da = comp_a[di]
                out_a = sa + da * (255 - sa) // 255
                if out_a == 0:
                    continue
                comp_r[di] = (r[si] * sa + comp_r[di] * da * (255 - sa) // 255) // out_a
                comp_g[di] = (g[si] * sa + comp_g[di] * da * (255 - sa) // 255) // out_a
                comp_b[di] = (b[si] * sa + comp_b[di] * da * (255 - sa) // 255) // out_a
                comp_a[di] = out_a

    comp_planes = [bytes(comp_r), bytes(comp_g), bytes(comp_b), bytes(comp_a)]
    layer_section = build_layer_section([{
        "name": l["name"], "top": l["top"], "left": l["left"],
        "bottom": l["bottom"], "right": l["right"],
        "channels": [(0, rendered[i][0]), (1, rendered[i][1]), (2, rendered[i][2]), (-1, rendered[i][3])],
    } for i, l in enumerate(layers)])
    data = psd_file(w, h, 4, 8, 3, comp_planes, compression=1, version=1, layer_section=layer_section)
    (out / "multilayer_rgba.psd").write_bytes(data)


def make_large_psb(out: Path) -> None:
    w, h = 6000, 4000
    # 4 列 × 3 行色块，便于 RLE 压缩并检查方向
    palette = [
        [(230, 40, 40), (40, 190, 80), (50, 90, 230), (245, 240, 240)],
        [(245, 205, 40), (40, 200, 210), (210, 60, 200), (140, 140, 140)],
        [(120, 20, 20), (20, 90, 40), (20, 40, 120), (20, 20, 20)],
    ]
    col_w = w // 4
    row_h = h // 3
    planes = [bytearray(), bytearray(), bytearray()]
    for y in range(h):
        row_i = min(y // row_h, 2)
        for x in range(w):
            col_i = min(x // col_w, 3)
            c = palette[row_i][col_i]
            planes[0].append(c[0])
            planes[1].append(c[1])
            planes[2].append(c[2])
    data = psd_file(w, h, 3, 8, 3, [bytes(p) for p in planes], compression=1, version=2)
    (out / "large_psb.psb").write_bytes(data)


def make_gray8(out: Path) -> None:
    w, h = 160, 120
    gray = channel_bytes(w, h, lambda x, y: (x * 255) // (w - 1))
    alpha = channel_bytes(w, h, lambda x, y: 255 if y < h // 2 else (y * 255) // (h - 1))
    data = psd_file(w, h, 2, 8, 1, [gray, alpha], compression=0)
    (out / "gray8.psd").write_bytes(data)


def make_cmyk8(out: Path) -> None:
    w, h = 160, 120
    # PSD CMYK 为反相存储：0=100% 油墨，255=0% 油墨。四象限：红、绿、蓝、白。
    def cmyk(x: int, y: int):
        if y < h // 2:
            return (255, 0, 0, 255) if x < w // 2 else (0, 255, 0, 255)   # 红 / 绿
        return (0, 0, 255, 255) if x < w // 2 else (255, 255, 255, 255)  # 蓝 / 白

    planes = [channel_bytes(w, h, lambda x, y, k=k: cmyk(x, y)[k]) for k in range(4)]
    data = psd_file(w, h, 4, 8, 4, planes, compression=0)
    (out / "cmyk8.psd").write_bytes(data)


def make_rgb16(out: Path) -> None:
    w, h = 160, 120
    r = channel_bytes(w, h, lambda x, y: 65535 if (x < w // 2 and y < h // 2) else 0 if (y < h // 2 or x >= w // 2) else 32768, depth=16)
    g = channel_bytes(w, h, lambda x, y: 65535 if (x >= w // 2 and y < h // 2) else 0 if y < h // 2 else (x * 65535) // (w - 1), depth=16)
    b = channel_bytes(w, h, lambda x, y: 65535 if (x < w // 2 and y >= h // 2) else 0 if y < h // 2 else (y * 65535) // (h - 1), depth=16)
    data = psd_file(w, h, 3, 16, 3, [r, g, b], compression=0)
    (out / "rgb16.psd").write_bytes(data)


def main() -> None:
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("testdata/psd")
    out.mkdir(parents=True, exist_ok=True)
    make_single_rgb(out)
    make_multilayer_rgba(out)
    make_large_psb(out)
    make_gray8(out)
    make_cmyk8(out)
    make_rgb16(out)
    for p in sorted(out.glob("*")):
        if p.is_file():
            print(f"{p.name}: {p.stat().st_size} bytes")


if __name__ == "__main__":
    main()