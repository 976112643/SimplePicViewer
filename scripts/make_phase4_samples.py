# -*- coding: utf-8 -*-
"""生成第四阶段回归用测试图：
- testdata/exif/   : 普通 JPG、带 EXIF Orientation 6/8/3 的竖拍 JPG（存储像素侧放，显示应转正）、PNG
- testdata/crop/   : 坐标网格图（1600x1000，可逐像素核对裁切选区）与大图（6000x4000）
- testdata/gallery/: 多格式缩略图目录（jpg/png/bmp/gif/webp/svg）
"""
import os, shutil, sys
from PIL import Image, ImageDraw, ImageFont

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TD = os.path.join(ROOT, "testdata")


def font(px):
    for f in (r"C:\Windows\Fonts\arialbd.ttf", r"C:\Windows\Fonts\arial.ttf", r"C:\Windows\Fonts\msyhbd.ttc"):
        if os.path.exists(f):
            try:
                return ImageFont.truetype(f, px)
            except Exception:
                pass
    return ImageFont.load_default()


def make_directional(w, h, label):
    """带明确上下左右标识的测试图：四角颜色块 + TOP/BOTTOM/LEFT/RIGHT 文字 + 箭头。"""
    im = Image.new("RGB", (w, h), (250, 250, 250))
    d = ImageDraw.Draw(im)
    c = min(w, h) // 5
    # 四角颜色块：左上红、右上绿、左下蓝、右下黄
    d.rectangle([0, 0, c, c], fill=(220, 40, 40))
    d.rectangle([w - c, 0, w, c], fill=(40, 180, 60))
    d.rectangle([0, h - c, c, h], fill=(40, 80, 220))
    d.rectangle([w - c, h - c, w, h], fill=(240, 200, 30))
    # 边缘色条：顶=品红、底=青、左=橙、右=紫
    t = max(12, c // 6)
    d.rectangle([c + 10, 0, w - c - 10, t], fill=(230, 60, 200))
    d.rectangle([c + 10, h - t, w - c - 10, h], fill=(0, 190, 200))
    d.rectangle([0, c + 10, t, h - c - 10], fill=(250, 140, 20))
    d.rectangle([w - t, c + 10, w, h - c - 10], fill=(140, 70, 220))
    f1 = font(max(28, min(w, h) // 10))
    f2 = font(max(20, min(w, h) // 22))
    # 上中：TOP ↑
    d.text((w // 2, c // 2 + t), "TOP ↑", fill=(20, 20, 20), font=f1, anchor="mm")
    d.text((w // 2, h - c // 2 - t), "BOTTOM ↓", fill=(20, 20, 20), font=f2, anchor="mm")
    # 左中/右中：竖排文字
    d.text((c // 2, h // 2), "LEFT", fill=(20, 20, 20), font=f2, anchor="mm")
    d.text((w - c // 2, h // 2), "RIGHT", fill=(20, 20, 20), font=f2, anchor="mm")
    # 中上：一个大三角箭头指向 TOP
    cx = w // 2
    d.polygon([(cx, h // 4 - c // 2), (cx - c // 2, h // 4 + c // 2), (cx + c // 2, h // 4 + c // 2)], fill=(30, 30, 30))
    d.text((w // 2, h // 2 + c // 3), label, fill=(90, 90, 90), font=f2, anchor="mm")
    return im


def ensure(name):
    p = os.path.join(TD, name)
    if os.path.isdir(p):
        for fn in os.listdir(p):
            fp = os.path.join(p, fn)
            if os.path.isfile(fp):
                os.remove(fp)
    else:
        os.makedirs(p, exist_ok=True)
    return p


def main():
    # ---------- 1) 方向样本 ----------
    d = ensure("exif")
    # 普通横图 JPG / PNG：1200x800
    L = make_directional(1200, 800, "normal 1200x800 jpg")
    L.save(os.path.join(d, "01_normal.jpg"), quality=93)
    P = make_directional(1200, 800, "plain 1200x800 png")
    P.save(os.path.join(d, "02_plain.png"))
    # 竖拍：显示应为 800x1200（宽 800 高 1200），存储像素侧放
    D = make_directional(800, 1200, "portrait display 800x1200")
    # Orientation=6：顺时针转 90° 才能显示 → 存储 = D 逆时针 90°
    s6 = D.transpose(Image.Transpose.ROTATE_90)
    exif = s6.getexif()
    exif[0x0112] = 6
    s6.save(os.path.join(d, "03_exif6.jpg"), quality=93, exif=exif)
    # Orientation=8：逆时针转 90° 才能显示 → 存储 = D 顺时针 90°
    s8 = D.transpose(Image.Transpose.ROTATE_270)
    exif = s8.getexif()
    exif[0x0112] = 8
    s8.save(os.path.join(d, "04_exif8.jpg"), quality=93, exif=exif)
    # Orientation=3：旋转 180°
    s3 = D.transpose(Image.Transpose.ROTATE_180)
    exif = s3.getexif()
    exif[0x0112] = 3
    s3.save(os.path.join(d, "05_exif3.jpg"), quality=93, exif=exif)
    # 无 EXIF 的普通竖图（对照）
    D.save(os.path.join(d, "06_plain_portrait.png"))
    print("exif samples:", sorted(os.listdir(d)))

    # ---------- 2) 裁切核对图 ----------
    c = ensure("crop")

    def pattern_image(W, H, rx, gy, bx):
        """每个像素颜色由坐标唯一决定：(x*rx%256, y*gy%256, (x+y)*bx%256)，逐像素可核对。"""
        R = bytes([(x * rx) & 255 for x in range(W)])
        Bsrc = bytes([(x * bx) & 255 for x in range(W + H)])
        buf = bytearray(W * H * 3)
        for y in range(H):
            g = (y * gy) & 255
            off = y * W * 3
            buf[off:off + W * 3:3] = R
            buf[off + 1:off + W * 3:3] = bytes([g]) * W
            buf[off + 2:off + W * 3:3] = Bsrc[y:y + W]
        return Image.frombytes("RGB", (W, H), bytes(buf))

    W, H = 1600, 1000
    g = pattern_image(W, H, 7, 11, 3)
    dr = ImageDraw.Draw(g)
    # 叠 100px 网格线与坐标文字（线是精确 1px，黑色）
    for x in range(0, W, 100):
        dr.line([(x, 0), (x, H - 1)], fill=(0, 0, 0), width=1)
    for y in range(0, H, 100):
        dr.line([(0, y), (W - 1, y)], fill=(0, 0, 0), width=1)
    for x in range(0, W, 100):
        dr.text((x + 4, 4), str(x), fill=(255, 255, 255), font=font(18))
    for y in range(0, H, 100):
        dr.text((4, y + 2), str(y), fill=(255, 255, 255), font=font(18))
    g.save(os.path.join(c, "grid_1600x1000.png"))
    # 大图（走 tile）：6000x4000，同款坐标色 + 200px 网格
    W2, H2 = 6000, 4000
    big = pattern_image(W2, H2, 3, 5, 7)
    bd = ImageDraw.Draw(big)
    for x in range(0, W2, 200):
        bd.line([(x, 0), (x, H2 - 1)], fill=(0, 0, 0), width=1)
    for y in range(0, H2, 200):
        bd.line([(0, y), (W2 - 1, y)], fill=(0, 0, 0), width=1)
    big.save(os.path.join(c, "big_6000x4000.png"))
    print("crop samples:", sorted(os.listdir(c)))

    # ---------- 3) 多格式画廊目录 ----------
    m = ensure("gallery")
    src = os.path.join(TD, "demo")
    names = []
    for i, fn in enumerate(sorted(os.listdir(src))[:8]):
        fp = os.path.join(src, fn)
        if os.path.isfile(fp):
            shutil.copy2(fp, os.path.join(m, "%02d_%s" % (i + 1, fn)))
            names.append("%02d_%s" % (i + 1, fn))
    base = Image.open(os.path.join(d, "01_normal.jpg")).resize((640, 427))
    base.save(os.path.join(m, "20_fmt_bmp.bmp"))
    base.save(os.path.join(m, "21_fmt_gif.gif"))
    base.save(os.path.join(m, "22_fmt_tif.tif"))
    base.convert("RGBA").save(os.path.join(m, "23_fmt_webp.webp"), quality=80)
    shutil.copy2(os.path.join(TD, "sample.svg"), os.path.join(m, "24_vec.svg"))
    # 竖拍 EXIF 也放一张，验证缩略图与打开方向一致
    shutil.copy2(os.path.join(d, "03_exif6.jpg"), os.path.join(m, "25_exif6_portrait.jpg"))
    print("gallery samples:", len(os.listdir(m)), sorted(os.listdir(m)))


if __name__ == "__main__":
    main()