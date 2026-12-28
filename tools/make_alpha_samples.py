"""生成带透明像素的测试图（PNG / GIF / WebP），用于验证透明区域棋盘格。

透明 HEIC 直接用 vendor 里的 libheif 测试样本复制过来。
"""
import math
import shutil
from pathlib import Path

from PIL import Image, ImageDraw

root = Path(r"E:\0Projects\rust_projects\picviewer")
out = root / "testdata" / "alpha"
out.mkdir(parents=True, exist_ok=True)


def gradient_pic(w, h):
    """透明底 + 彩色渐变圆环 + 半透明方块 + 白色山形，边缘留出透明区。"""
    im = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    px = im.load()
    cx, cy = w * 0.42, h * 0.5
    r_out, r_in = min(w, h) * 0.42, min(w, h) * 0.18
    for y in range(h):
        for x in range(w):
            d = math.hypot(x - cx, y - cy)
            if r_in <= d <= r_out:
                t = (d - r_in) / (r_out - r_in)
                a = int(255 * (1.0 - 0.65 * t))
                px[x, y] = (int(40 + 180 * t), int(90 + 80 * (1 - t)), 235, a)
            elif d < r_in:
                # 圆心内半透明浅色
                a = int(200 * (d / r_in))
                px[x, y] = (255, 255, 255, a)
    d = ImageDraw.Draw(im)
    # 右上角：全不透明色块
    d.rectangle([w * 0.72, h * 0.12, w * 0.92, h * 0.40], fill=(255, 196, 64, 255))
    # 右下角：完全透明区域里画一个半透明圆
    d.ellipse([w * 0.72, h * 0.58, w * 0.92, h * 0.86], fill=(60, 200, 120, 130))
    return im


png = gradient_pic(960, 640)
png.save(out / "透明圆环.png")

# GIF：调色板透明（index 0 = 透明）
gif = Image.new("P", (640, 480), 0)
pal = [0, 0, 0] + [255, 80, 80] + [80, 200, 120] + [255, 220, 90] + [70, 140, 250] + [
    255, 255, 255
]
while len(pal) < 768:
    pal += [0, 0, 0]
gif.putpalette(pal[:768])
dg = ImageDraw.Draw(gif)
dg.ellipse([120, 80, 520, 400], fill=4)
dg.rectangle([200, 160, 420, 300], fill=2)
dg.rectangle([260, 190, 360, 260], fill=1)
gif.save(out / "透明圆环.gif", transparency=0)

webp = gradient_pic(960, 640)
webp.save(out / "透明圆环.webp", lossless=True)

heic = root / "vendor" / "src" / "libheif" / "tests" / "data" / "with-alpha-512x512.heic"
if heic.exists():
    shutil.copyfile(heic, out / "透明_heic.heic")

# 参照：纯不透明 JPG（不应出现棋盘格）
opaque = Image.new("RGB", (960, 640), (32, 96, 160))
do = ImageDraw.Draw(opaque)
do.ellipse([160, 80, 800, 560], fill=(240, 220, 60))
opaque.save(out / "不透明参照.jpg", quality=92)

for p in sorted(out.iterdir()):
    print(p.name, p.stat().st_size)