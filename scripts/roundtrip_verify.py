# -*- coding: utf-8 -*-
"""写盘 round-trip 独立解码验证：用 Pillow 读回 exe 界面流程产出的文件，与源图对应区域逐像素/容差比对。

产物（testdata/roundtrip/*）：
  src_1200x800_copy_2.png   另存为 PNG
  src_1200x800_copy.jpg     另存为 JPG（q90）
  src_1200x800_copy_2.webp  另存为 WebP（q90 有损）
  src_1200x800_copy_2_2.png 裁切（默认 8% 内缩：x=96,y=64,w=1008,h=672）→ PNG
  src_1200x800_copy_2.jpg   裁切 → JPG
  src_1200x800_copy_3.png   改尺寸（36%：432×288）→ PNG
  src_1200x800_copy_3.webp  改尺寸（432×288）→ WebP
"""
import os
import sys

from PIL import Image

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
D = os.path.join(ROOT, "testdata", "roundtrip")
SRC = os.path.join(D, "src_1200x800.png")
CROP = (96, 64, 96 + 1008, 64 + 672)
RESIZE = (432, 288)

fails = []


def stat(a, b):
    """两幅同尺寸图逐像素比较：返回 (mae, max, p99)。"""
    assert a.size == b.size, f"size {a.size} != {b.size}"
    pa, pb = a.tobytes(), b.tobytes()
    n = len(pa)
    s = 0
    mx = 0
    hist = [0] * 256
    for x, y in zip(pa, pb):
        d = abs(x - y)
        s += d
        if d > mx:
            mx = d
        hist[d] += 1
    acc = 0
    p99 = 0
    for d in range(256):
        acc += hist[d]
        if acc >= n * 0.99:
            p99 = d
            break
    return s / n, mx, p99


def check(name, got, want, mae_max, max_max, exact=False):
    a = got.convert("RGBA")
    b = want.convert("RGBA")
    mae, mx, p99 = stat(a, b)
    ok = (mx == 0) if exact else (mae <= mae_max)
    if not ok:
        fails.append(name)
    tag = "PASS" if ok else "FAIL"
    print(
        f"[{tag}] {name:38s} size={got.size} mode={got.mode:4s} "
        f"mae={mae:6.3f} p99={p99:3d} max={mx:3d}"
    )


def main():
    src = Image.open(SRC)
    print(f"source: {SRC}  {src.size} {src.mode} ({os.path.getsize(SRC)} B)")
    src_rgba = src.convert("RGBA")
    crop_ref = src_rgba.crop(CROP)
    resize_ref = src_rgba.resize(RESIZE, Image.Resampling.LANCZOS)

    # 1) 另存为 PNG：无损，必须逐像素一致
    p = os.path.join(D, "src_1200x800_copy_2.png")
    check("SaveAs PNG (exact)", Image.open(p), src_rgba, 0, 0, exact=True)

    # 2) 另存为 JPG q90：有损
    p = os.path.join(D, "src_1200x800_copy.jpg")
    check("SaveAs JPG q90", Image.open(p), src_rgba, 8.0, 120)

    # 3) 另存为 WebP q90：有损
    p = os.path.join(D, "src_1200x800_copy_2.webp")
    check("SaveAs WebP q90", Image.open(p), src_rgba, 10.0, 160)

    # 4) 裁切 → PNG：与源图 (96,64,1104,736) 逐像素一致
    p = os.path.join(D, "src_1200x800_copy_2_2.png")
    check("Crop -> PNG (exact vs src region)", Image.open(p), crop_ref, 0, 0, exact=True)

    # 5) 裁切 → JPG q90
    p = os.path.join(D, "src_1200x800_copy_2.jpg")
    check("Crop -> JPG q90", Image.open(p), crop_ref, 8.0, 120)

    # 6) 改尺寸 36% → PNG：与 Pillow Lanczos 重采样比对（两套实现滤波器截止略有差异）
    p = os.path.join(D, "src_1200x800_copy_3.png")
    got = Image.open(p)
    if got.size != RESIZE:
        fails.append("Resize PNG size")
        print(f"[FAIL] Resize -> PNG size={got.size} want={RESIZE}")
    check("Resize 432x288 -> PNG (vs Pillow Lanczos)", got, resize_ref, 4.0, 120)

    # 7) 改尺寸 36% → WebP q90
    p = os.path.join(D, "src_1200x800_copy_3.webp")
    got = Image.open(p)
    if got.size != RESIZE:
        fails.append("Resize WebP size")
        print(f"[FAIL] Resize -> WebP size={got.size} want={RESIZE}")
    check("Resize 432x288 -> WebP q90", got, resize_ref, 7.0, 160)

    # 8) 结构完整性：解码后逐行检查，排除「竖条纹/花屏」类 stride 错位（行内相邻列差分异常）
    for fn in [
        "src_1200x800_copy_2.png",
        "src_1200x800_copy.jpg",
        "src_1200x800_copy_2.webp",
    ]:
        im = Image.open(os.path.join(D, fn)).convert("RGB")
        w, h = im.size
        px = im.load()
        # 水平相邻像素平均差：整幅图若按错误 stride 写入会出现周期性整列错位（差分骤增）
        tot = 0
        cnt = 0
        for y in range(0, h, 37):
            for x in range(0, w - 1, 1):
                a = px[x, y]
                b = px[x + 1, y]
                tot += abs(a[0] - b[0]) + abs(a[1] - b[1]) + abs(a[2] - b[2])
                cnt += 3
        ref = src_rgba.convert("RGB")
        rp = ref.load()
        if w == 1200 and h == 800:
            rtot = 0
            rcnt = 0
            for y in range(0, h, 37):
                for x in range(0, w - 1, 1):
                    a = rp[x, y]
                    b = rp[x + 1, y]
                    rtot += abs(a[0] - b[0]) + abs(a[1] - b[1]) + abs(a[2] - b[2])
                    rcnt += 3
            ref_avg = rtot / rcnt
        else:
            ref_avg = 0
        avg = tot / cnt
        # 若 stride 错位，水平差分会接近源图噪声水平（几十）而不是平滑渐变（<8）
        ok = avg < 12.0
        if not ok:
            fails.append(f"stripe-check {fn}")
        print(
            f"[{'PASS' if ok else 'FAIL'}] stripe/stride check {fn:28s} "
            f"h-adj-diff={avg:.2f} (ref {ref_avg:.2f})"
        )

    print("\nRESULT:", "ALL PASS" if not fails else f"FAIL {fails}")
    return 0 if not fails else 1


if __name__ == "__main__":
    sys.exit(main())