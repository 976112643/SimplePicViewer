"""按 WCAG 2.x 计算两套主题里各「文字色 / 底色」组合的对比度（正文要求 >= 4.5:1）。"""


def lin(c):
    c = c / 255
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def lum(h):
    r, g, b = int(h[1:3], 16), int(h[3:5], 16), int(h[5:7], 16)
    return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)


def cr(a, b):
    la, lb = lum(a), lum(b)
    hi, lo = max(la, lb), min(la, lb)
    return (hi + 0.05) / (lo + 0.05)


THEMES = {
    "dark": dict(
        bg="#1B1D21", canvas="#141619", bar="#25282D", hover="#32363C",
        text="#E6E8EB", text_dim="#9AA0A8", accent_text="#66ADFF", danger_text="#FFA8A0",
        accent_fill="#2A6BD1", danger="#C42B1C", on_accent="#FFFFFF",
        scrim_text="#9AA0A8",
    ),
    "light": dict(
        bg="#F6F7F9", canvas="#E9EBEE", bar="#FFFFFF", hover="#ECEEF3",
        text="#1F2328", text_dim="#5E656E", accent_text="#175CB8", danger_text="#C42B1C",
        accent_fill="#2A6BD1", danger="#C42B1C", on_accent="#FFFFFF",
        scrim_text="#F0F1F3",
    ),
}

worst = 99.0
for name, t in THEMES.items():
    print("==", name)
    rows = []
    for fg in ["text", "text_dim", "accent_text", "danger_text"]:
        for bg in ["bg", "bar", "canvas", "hover"]:
            rows.append((f"{fg} on {bg}", cr(t[fg], t[bg])))
    rows.append(("on_accent on accent_fill", cr(t["on_accent"], t["accent_fill"])))
    rows.append(("on_accent on danger", cr(t["on_accent"], t["danger"])))
    # 裁切状态行：浮在「画布 + 150/255 黑遮罩」上
    def over_black(hex_color, alpha):
        r, g, b = int(hex_color[1:3], 16), int(hex_color[3:5], 16), int(hex_color[5:7], 16)
        k = 1 - alpha / 255
        return "#%02X%02X%02X" % (round(r * k), round(g * k), round(b * k))

    scrim_bg = over_black(t["canvas"], 150)
    rows.append(("scrim_text on 裁切遮罩底", cr(t["scrim_text"], scrim_bg)))
    for k, v in rows:
        flag = "OK " if v >= 4.5 else "LOW"
        print(f"  {flag} {v:5.2f}  {k}")
        worst = min(worst, v)
print("worst =", round(worst, 2))
