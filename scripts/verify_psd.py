#!/usr/bin/env python3
"""PSD/PSB 插件与样本自检（纯标准库）。

用法：
    python scripts/verify_psd.py [--exe 路径]

检查项：
1. --plugins 能发现 psd_decoder（api=1、psd/psb、enabled=true），探针解码成功；
2. 6 个样本经 --decode 解码成功，尺寸/插件/非零采样/采样色值和与独立计算一致；
3. 设置里关闭 psd_decoder 后，--plugins 显示 enabled=false 且探针跳过，--decode 给出关闭提示；
4. 不支持的颜色模式 / 超限尺寸 / 截断文件返回明确错误文本；
5. 缺少插件目录时给出缺失提示，不崩溃。
全部通过退出码 0，否则 1。
"""

from __future__ import annotations

import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def run(exe: Path, args: list[str], env_extra: dict[str, str] | None = None) -> str:
    env = os.environ.copy()
    if env_extra:
        env.update(env_extra)
    p = subprocess.run(
        [str(exe), *args],
        cwd=str(ROOT),
        env=env,
        capture_output=True,
        timeout=120,
    )
    out = p.stdout.decode("utf-8", errors="replace")
    err = p.stderr.decode("utf-8", errors="replace")
    if err.strip():
        out += "\n[stderr]\n" + err
    return out


def sample_stats(w: int, h: int, get_rgb) -> tuple[int, int]:
    n = w * h
    step = max(n // 4096, 1)
    nz = 0
    s = 0
    i = 0
    while i < n:
        x = i % w
        y = i // w
        r, g, b = get_rgb(x, y)
        if (r | g | b) != 0:
            nz += 1
        s += b + g + r
        i += step
    return nz, s


def expected_single_rgb():
    def color(x, y):
        if y < 128:
            return (230, 50, 50) if x < 192 else (50, 190, 90)
        return (50, 100, 230) if x < 192 else (245, 205, 50)
    return sample_stats(384, 256, color)


def expected_multilayer_rgba():
    w, h = 320, 240
    layers = [
        (20, 20, 160, 160, lambda x, y: ((230, 50, 50), 170)
         if (x - 90) ** 2 + (y - 90) ** 2 <= 68 ** 2 else ((0, 0, 0), 0)),
        (120, 70, 300, 220, lambda x, y: ((40, 110, 230), 190)
         if 120 <= x < 300 and 70 <= y < 220 else ((0, 0, 0), 0)),
    ]

    def color(x, y):
        r, g, b, a = 0, 0, 0, 0
        for left, top, right, bottom, fn in layers:
            if not (left <= x < right and top <= y < bottom):
                continue
            (sr, sg, sb), sa = fn(x, y)
            if sa == 0:
                continue
            out_a = sa + a * (255 - sa) // 255
            if out_a == 0:
                continue
            r = (sr * sa + r * a * (255 - sa) // 255) // out_a
            g = (sg * sa + g * a * (255 - sa) // 255) // out_a
            b = (sb * sa + b * a * (255 - sa) // 255) // out_a
            a = out_a
        return r, g, b
    return sample_stats(w, h, color)


def expected_large_psb():
    palette = [
        [(230, 40, 40), (40, 190, 80), (50, 90, 230), (245, 240, 240)],
        [(245, 205, 40), (40, 200, 210), (210, 60, 200), (140, 140, 140)],
        [(120, 20, 20), (20, 90, 40), (20, 40, 120), (20, 20, 20)],
    ]

    def color(x, y):
        return palette[min(y // (4000 // 3), 2)][min(x // (6000 // 4), 3)]
    return sample_stats(6000, 4000, color)


def expected_gray8():
    def color(x, y):
        g = (x * 255) // 159
        return g, g, g
    return sample_stats(160, 120, color)


def expected_cmyk8():
    def color(x, y):
        if y < 60:
            c, m, yy, k = (255, 0, 0, 255) if x < 80 else (0, 255, 0, 255)
        else:
            c, m, yy, k = (0, 0, 255, 255) if x < 80 else (255, 255, 255, 255)
        return c * k // 255, m * k // 255, yy * k // 255
    return sample_stats(160, 120, color)


def expected_rgb16():
    def scale(v):
        return (v * 255 + 32767) // 65535

    def color(x, y):
        r = 65535 if (x < 80 and y < 60) else 0 if (y < 60 or x >= 80) else 32768
        g = 65535 if (x >= 80 and y < 60) else 0 if y < 60 else (x * 65535) // 159
        b = 65535 if (x < 80 and y >= 60) else 0 if y < 60 else (y * 65535) // 119
        return scale(r), scale(g), scale(b)
    return sample_stats(160, 120, color)


SAMPLES = [
    ("single_rgb.psd", 384, 256, expected_single_rgb),
    ("multilayer_rgba.psd", 320, 240, expected_multilayer_rgba),
    ("large_psb.psb", 6000, 4000, expected_large_psb),
    ("gray8.psd", 160, 120, expected_gray8),
    ("cmyk8.psd", 160, 120, expected_cmyk8),
    ("rgb16.psd", 160, 120, expected_rgb16),
]


def make_minimal_psd(w: int, h: int, mode: int = 3, depth: int = 8, version: int = 1) -> bytes:
    b = bytearray()
    b.extend(b"8BPS")
    b.extend(struct.pack(">H", version))
    b.extend(b"\x00" * 6)
    b.extend(struct.pack(">HIIHH", 3, h, w, depth, mode))
    b.extend(struct.pack(">I", 0))
    b.extend(struct.pack(">I", 0))
    if version == 2:
        b.extend(struct.pack(">Q", 0))
    else:
        b.extend(struct.pack(">I", 0))
    b.extend(struct.pack(">H", 0))
    b.extend(b"\x00" * (w * h * 3))
    return bytes(b)


def main() -> int:
    exe = None
    if "--exe" in sys.argv:
        i = sys.argv.index("--exe")
        exe = Path(sys.argv[i + 1]).resolve()
    if exe is None:
        cand = ROOT / "_target" / "release" / "SimplePicViewer.exe"
        exe = cand if cand.exists() else ROOT / "dist" / "SimplePicViewer.exe"
    if not exe.exists():
        print(f"FAIL 找不到主程序: {exe}")
        return 1
    if not (exe.parent / "plugins" / "psd_decoder" / "psd_decoder.dll").exists():
        print(f"FAIL 主程序目录缺少插件: {exe.parent / 'plugins' / 'psd_decoder'}")
        return 1

    fails = 0

    def check(ok: bool, name: str, detail: str = "") -> None:
        nonlocal fails
        if ok:
            print(f"[PASS] {name}")
        else:
            fails += 1
            print(f"[FAIL] {name} {detail}")

    # 1. --plugins
    probe = "testdata/psd/single_rgb.psd"
    out = run(exe, ["--plugins", probe])
    check(
        "OK id=psd_decoder" in out
        and "api=1" in out
        and "ext=psd,psb" in out
        and "enabled=true" in out,
        "--plugins 发现 psd_decoder（api=1 / psd,psb / enabled=true）",
        out,
    )
    check("DECODE OK plugin=psd_decoder 384×256 bytes=393216" in out, "--plugins 探针解码成功", out)

    # 2. --decode 样本
    sample_paths = [f"testdata/psd/{name}" for name, *_ in SAMPLES]
    out = run(exe, ["--decode", *sample_paths])
    for name, w, h, exp_fn in SAMPLES:
        nz, s = exp_fn()
        # 找到该样本对应的 DECODE OK 行
        line = next((ln for ln in out.splitlines() if f"file=testdata\\psd\\{name}" in ln or f"file=testdata/psd/{name}" in ln), "")
        ok = (
            "DECODE OK" in line
            and "plugin=psd_decoder" in line
            and f"{w}×{h}" in line
            and "orient=1" in line
            and f"nonzero={nz}" in line
            and f"sum={s}" in line
        )
        check(ok, f"--decode {name}（{w}×{h}，采样 nonzero={nz} sum={s}）", line or out)
    check("DECODE SUMMARY files=6 err=0" in out, "--decode 汇总 6 个样本 0 错误", out)

    # 3. 插件开关（隔离配置目录）
    with tempfile.TemporaryDirectory(prefix="psd_cfg_", dir=str(ROOT / "_target")) as td:
        cfg = {
            "first_run_done": True,
            "assoc_prompted": True,
            "theme_str": "dark",
            "assoc_exts": ["psd", "psb"],
            "plugin_enabled": {"psd_decoder": False},
            "cache_mb": 512,
            "max_decode_mp": 320,
            "fit_on_open": True,
        }
        (Path(td) / "settings.json").write_text(json.dumps(cfg, ensure_ascii=False), encoding="utf-8")
        env = {"PICVIEWER_SETTINGS_DIR": td}
        out_off = run(exe, ["--plugins", probe], env)
        check(
            "OK id=psd_decoder" in out_off and "enabled=false" in out_off and "DECODE SKIP 插件已关闭" in out_off,
            "关闭插件后 --plugins 显示 enabled=false 且探针跳过",
            out_off,
        )
        out_dec = run(exe, ["--decode", "testdata/psd/single_rgb.psd"], env)
        check(
            "DECODE ERR" in out_dec and "解码插件已被关闭" in out_dec and "设置 → 插件" in out_dec,
            "关闭插件后 --decode 给出明确的关闭提示",
            out_dec,
        )
        # 打开插件后同一配置目录应恢复解码
        cfg["plugin_enabled"]["psd_decoder"] = True
        (Path(td) / "settings.json").write_text(json.dumps(cfg, ensure_ascii=False), encoding="utf-8")
        out_on = run(exe, ["--plugins", probe], env)
        check(
            "enabled=true" in out_on and "DECODE OK plugin=psd_decoder" in out_on,
            "重新开启插件后无需重启即可解码",
            out_on,
        )

    # 4. 异常文件明确报错
    with tempfile.TemporaryDirectory(prefix="psd_err_", dir=str(ROOT / "_target")) as td:
        tdp = Path(td)
        files = {
            "unsupported_mode.psd": make_minimal_psd(4, 4, mode=9),
            "unsupported_depth.psd": make_minimal_psd(4, 4, depth=32),
            "too_large.psd": make_minimal_psd(30001, 1),
            "truncated.psd": (ROOT / "testdata/psd/single_rgb.psd").read_bytes()[:-120],
        }
        for n, data in files.items():
            (tdp / n).write_bytes(data)
        out_err = run(exe, ["--decode", *[str(tdp / n) for n in files]])
        check("DECODE ERR" in out_err and "插件不支持该文件" in out_err and "错误码 -1" in out_err, "不支持的模式/位深给出明确错误", out_err)
        check("图像尺寸超过解码上限" in out_err and "错误码 -5" in out_err, "超大尺寸给出明确错误", out_err)
        check("文件内容损坏" in out_err and "错误码 -3" in out_err, "截断文件给出明确错误", out_err)
        check("DECODE SUMMARY files=4 err=4" in out_err, "异常文件全部按错误返回，无崩溃", out_err)

    # 5. 缺失插件目录
    with tempfile.TemporaryDirectory(
        prefix="psd_noplugin_", dir=str(ROOT / "_target"), ignore_cleanup_errors=True
    ) as td:
        exe2 = Path(td) / "SimplePicViewer.exe"
        shutil.copy2(exe, exe2)
        out_np = run(exe2, ["--decode", "testdata/psd/single_rgb.psd"])
        check(
            "未找到 PSD/PSB 解码插件" in out_np and "DECODE ERR" in out_np,
            "缺少插件目录时给出明确缺失提示",
            out_np,
        )

    print(f"\nPSD 自检结束：{'全部通过' if fails == 0 else f'失败 {fails} 项'}")
    return 0 if fails == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())