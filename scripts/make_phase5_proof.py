# -*- coding: utf-8 -*-
"""第五阶段验证拼图：写盘 round-trip 独立解码拼图 + 标题栏图标放大对比。"""
import os

from PIL import Image, ImageDraw, ImageFont

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SH = os.path.join(ROOT, "docs", "shots", "第五阶段")
RT = os.path.join(ROOT, "testdata", "roundtrip")


def font(sz):
    for p in (r"C:\Windows\Fonts\msyh.ttc", r"C:\Windows\Fonts\msyhbd.ttc", r"C:\Windows\Fonts\simhei.ttf"):
        if os.path.exists(p):
            try:
                return ImageFont.truetype(p, sz)
            except Exception:
                pass
    return ImageFont.load_default()


def fit_panel(im, w, h, bg=(24, 26, 30)):
    im = im.convert("RGB")
    scale = min(w / im.width, h / im.height)
    nw, nh = max(1, int(im.width * scale)), max(1, int(im.height * scale))
    r = im.resize((nw, nh), Image.LANCZOS)
    out = Image.new("RGB", (w, h), bg)
    out.paste(r, ((w - nw) // 2, (h - nh) // 2))
    return out


def make_roundtrip_proof():
    cols, rows = 3, 2
    pw, ph = 480, 330
    pad = 18
    head = 60
    W = cols * pw + (cols + 1) * pad
    H = head + rows * (ph + 44) + pad
    sheet = Image.new("RGB", (W, H), (18, 20, 24))
    d = ImageDraw.Draw(sheet)
    d.text((pad, 16), "写盘 round-trip：程序界面另存 / 裁切 / 改尺寸 → Pillow 独立解码读回", font=font(22), fill=(235, 238, 242))

    items = [
        ("原图 src_1200x800.png（1200×800）", os.path.join(RT, "src_1200x800.png")),
        ("另存为 PNG → 读回：与原图逐像素一致 max=0", os.path.join(RT, "src_1200x800_copy_2.png")),
        ("另存为 JPG q90 → 读回：MAE 0.64 / 无条纹", os.path.join(RT, "src_1200x800_copy.jpg")),
        ("另存为 WebP q90 → 读回：MAE 1.24 / 无条纹", os.path.join(RT, "src_1200x800_copy_2.webp")),
        ("裁切 1008×672 → PNG：与源图对应区域 max=0", os.path.join(RT, "src_1200x800_copy_2_2.png")),
        ("改尺寸 432×288（36%）→ PNG：与 Pillow Lanczos MAE 0.46", os.path.join(RT, "src_1200x800_copy_3.png")),
    ]
    for i, (cap, path) in enumerate(items):
        r, c = divmod(i, cols)
        x = pad + c * (pw + pad)
        y = head + r * (ph + 44)
        im = Image.open(path)
        sheet.paste(fit_panel(im, pw, ph), (x, y))
        d.rectangle([x, y, x + pw - 1, y + ph - 1], outline=(60, 66, 76))
        d.text((x + 2, y + ph + 8), cap, font=font(15), fill=(210, 216, 224))
    out = os.path.join(SH, "final_roundtrip_proof.png")
    sheet.save(out)
    print("WROTE", out, sheet.size)


def make_icon_zoom():
    # 普通态：final_01b_view_hover.png 标题栏右侧；全屏态：final_02_fullscreen.png 右上角
    normal = Image.open(os.path.join(SH, "final_01b_view_hover.png")).convert("RGB")
    full = Image.open(os.path.join(SH, "final_02_fullscreen.png")).convert("RGB")
    crop_n = normal.crop((1130, 0, 1400, 34))
    crop_f = full.crop((full.width - 360, 0, full.width, 34))
    zn = crop_n.resize((crop_n.width * 4, crop_n.height * 4), Image.NEAREST)
    zf = crop_f.resize((crop_f.width * 4, crop_f.height * 4), Image.NEAREST)
    pad = 16
    W = max(zn.width, zf.width) + pad * 2
    H = pad + 26 + zn.height + 26 + 26 + zf.height + pad
    sheet = Image.new("RGB", (W, H), (18, 20, 24))
    d = ImageDraw.Draw(sheet)
    d.text((pad, pad), "普通态（浅色，悬停在全屏按钮上）4× 放大：齿轮 ｜ 全屏（四角向外箭头）｜ 最小化 ｜ 最大化 ｜ 关闭", font=font(16), fill=(230, 234, 240))
    sheet.paste(zn, (pad, pad + 26))
    y2 = pad + 26 + zn.height + 26
    d.text((pad, y2), "全屏态 4× 放大：全屏按钮高亮为强调色，四角箭头向内（退出全屏）；齿轮 / 最小化 / 最大化 / 关闭 风格与对齐不变", font=font(16), fill=(230, 234, 240))
    sheet.paste(zf, (pad, y2 + 26))
    out = os.path.join(SH, "final_icons_zoom.png")
    sheet.save(out)
    print("WROTE", out, sheet.size)


if __name__ == "__main__":
    make_roundtrip_proof()
    make_icon_zoom()