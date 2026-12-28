from PIL import Image

src = r"E:\0Projects\rust_projects\picviewer\assets\icon_1024.png"
out_ico = r"E:\0Projects\rust_projects\picviewer\assets\icon.ico"
out_preview = r"E:\0Projects\rust_projects\picviewer\assets\icon_preview.png"

im = Image.open(src).convert("RGBA")
bbox = im.getchannel("A").point(lambda a: 255 if a > 8 else 0).getbbox()
im = im.crop(bbox)
side = max(im.size)
pad = int(side * 0.03)
canvas = Image.new("RGBA", (side + pad * 2, side + pad * 2), (0, 0, 0, 0))
canvas.paste(im, ((canvas.size[0] - im.size[0]) // 2, (canvas.size[1] - im.size[1]) // 2))
master = canvas.resize((1024, 1024), Image.LANCZOS)
master.save(r"E:\0Projects\rust_projects\picviewer\assets\icon_1024_trim.png")

sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
icons = [master.resize((s, s), Image.LANCZOS) for s in sizes]
icons[-1].save(out_ico, format="ICO", sizes=[(s, s) for s in sizes], append_images=icons[:-1])

# 预览条：白/深两底
w = sum(sizes) + 20 * (len(sizes) + 1)
h = 256 + 60
prev = Image.new("RGB", (w, h), (245, 246, 248))
x = 20
for ic in reversed(icons):
    prev.paste(ic, (x, (h - ic.size[1]) // 2), ic)
    x += ic.size[0] + 20
prev.save(out_preview)
print("ico ok", out_ico)
# 供程序内嵌的原始 RGBA 位图（与 ico 各尺寸同源）：窗口图标 / 标题栏 / 设置页 / 引导卡片
for s in [16, 20, 24, 32, 48, 256]:
    ic = master.resize((s, s), Image.LANCZOS)
    with open(rf"E:\0Projects\rust_projects\picviewer\assets\icon_{s}.rgba", "wb") as f:
        f.write(ic.tobytes())
print("raw rgba ok", [16, 20, 24, 32, 48, 256])
