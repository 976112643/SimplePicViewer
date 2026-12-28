# 简单图片查看器 · 第七阶段报告（弹窗遮罩规则 / 真全屏 / Delete 删除链路 / 画布实时重排 / 低延迟呈现）

采样机器：QUANWPC（Xeon E5-2650 / 32GB / GTX 1650 / 1920×1080 屏幕，系统应用主题为浅色）
图形后端：eframe 实际选用 **Vulkan**（`adapter=NVIDIA GeForce GTX 1650 driver=621.24`，`%TEMP%\simplepicviewer.log` 的 `[gpu]` 行）
构建：`rustc 1.101.0 x86_64-pc-windows-msvc`，`cargo build --release`（lto=fat / codegen-units=1 / strip）
采集日期：2026-12-28
验证用构建：`dist\SimplePicViewer.exe`（与 `_target\release\SimplePicViewer.exe` 同一文件，SHA-256 一致），全部截图由该 exe 真实窗口驱动（`scripts\p6_probe.ps1`，Win32 鼠标键盘事件 + `CopyFromScreen`）。

---

## 1. 交付物

| 项 | 值 |
| --- | --- |
| 可执行文件 | `E:\0Projects\rust_projects\picviewer\dist\SimplePicViewer.exe` |
| 体积 | 13,158,400 字节（≈12.55 MiB） |
| SHA-256 | `0BC8FAC25ACF1CC97B37B307B6FA5B956AB3B19A25032AEBF65F347892D486BD` |
| 公网下载 | https://aka.doubaocdn.com/s/RJOy9UR1g2 |

`dist\` 目录结构：`SimplePicViewer.exe`、`使用说明.txt`（已同步）、`plugins\svg_decoder\`。

---

## 2. 需求对照

| # | 需求 | 状态 | 关键证据 |
| --- | --- | --- | --- |
| ① | 所有弹窗遮罩点击 / 拖动 / Esc 均不关闭，只能由弹窗自身按钮关闭 | 已完成并实测 | 5 个遮罩（设置 / 改尺寸 / 另存为 / 首次引导 / 删除确认）仅 `allocate_response(Sense::click_and_drag())` 拦截输入，不接 `clicked()`；4 个弹窗移除 `Esc` 关闭分支。release 截图 `mask_01`–`mask_10`、`mask_13`、`mask_14`、`wizard_01`–`wizard_05`：点遮罩/拖动/按 Esc 后弹窗保持正常亮度与可操作性，分别由「完成 / 取消 / 取消 / 跳过」关闭。裁切没有独立退出确认弹窗：`crop_01_enter` 显示底部「取消」，点「取消」直接回到看图（`crop_02_cancelled`）。 |
| ② | 真全屏：无边框覆盖整屏含任务栏、隐藏标题栏/工具条/状态行、Esc 退出恢复窗口与 UI | 已完成并实测 | `fs_trace.txt`：点击全屏按钮后 `rect=(0,0)-(1920,1080) 1920x1080 zoom=False`（非最大化，含任务栏），退出后 `rect=(20,130)-(1420,1030) 1400x900`。`fs_02_full` 只显示图片；`fs_03_next` 全屏内 → 切到第 2 张；`fs_04_zoom` 滚轮缩放出现小地图；`fs_05_menu` 右键菜单；`fs_06_menu_closed` Esc 先关菜单；`fs_07_after_esc` 再 Esc 退出并恢复标题栏、工具条、状态行与窗口位置。 |
| ③ | Delete 键确认删除并切下一张 | 已完成并实测 | `del_test2`（`d1.png,d2.jpg,d3.png`）：`del_01_before` → Delete → `del_02_confirm`；点遮罩 `del_03_after_mask` 与 Esc `del_04_after_esc` 均保持确认卡片；点「移到回收站」后 `del_05_next` 显示 `d2.jpg`、序号 `1/2`、toast「已移到回收站：d1.png」，目录剩余 `d2.jpg,d3.png`。单图 `del_single2\only1.png`：`single_02_confirm` → 确认 → `single_03_empty` 回到空态 + toast，目录清空。右键菜单打开时按 Delete 不弹确认（`del_menu_after_del`，菜单保留）；设置弹窗打开时按 Delete 不弹确认（`del_settings_no_dialog`，设置保留）。 |
| ④ | 窗口缩放 / 最大化还原 / 全屏切换时画布同帧重排；适应模式重新 fit 居中，手动缩放平移夹回新画布，缩放中锁瓦片级别避免空白 | 已完成并实测 | fit：`layout_trace.txt` 右边缘缩放 `1400×900 → 1294×900`（`layout_02_shrunk` 图片立即重新 fit 居中）、双击标题栏 `1936×1056 zoom=True`（`layout_03_max` 居中放大）、再双击还原 `1294×900`（`layout_04_restored` 居中）。手动：`manual_01_zoomed` 滚轮放大 → 拖窄到 `560×900`（`manual_02_shrunk`）再拖矮到 `560×572`（`manual_03_shrunk_h`），图片填满新画布无空白；按 `0` 后重新 fit 居中 43%（`manual_04_key0`）。瓦片平滑：`render::build_frame(..., hold_level)` 目标级别未齐时沿用旧级别绘制，缩放期间锁定 `resize_level`。 |
| ⑤ | 低延迟呈现实验：默认 `desired_maximum_frame_latency=Some(1)` + `AutoNoVsync`，对比 Mailbox / Fifo+1 / 旧默认，出数据，保留启动参数回退 | 已完成并实测，默认取 **fifo**（Fifo + 帧延迟 1） | 四种模式 release 两轮测量（§4.1）：AutoNoVsync 与 Mailbox 在原生拖动时运行到 ~550fps、单核占用 96–102%（2s 拖动耗 CPU 1.92–2.05s），属明显空转；Fifo+1 稳态 59–67fps、拖动时 CPU 0.25–0.36s（12.5–18% 单核）。默认改为 `fifo`，仍保留帧延迟上限 1；`--present auto|mailbox|fifo|fifo-default` 或 `PICVIEWER_PRESENT` 可切回（命令行优先，未知值回退 `fifo`）。启动日志写 `[present] mode=… requested=… desired_maximum_frame_latency=…`。 |
| ⑥ | 原生 `WM_NCHITTEST → HTCAPTION` 拖动真实鼠标生效，加命中/未命中日志，标题栏拖动完全交系统，不走 egui `drag_window()` | 已完成并实测 | `wnd_native_release.txt`（release + `PICVIEWER_WND_LOG`）：标题栏 `NCHITTEST (450,16)→HTCAPTION`、齿轮 `(1176,16)→HTCLIENT`、画布 `(500,466)→HTCLIENT`、右边缘 `(1398,450)→HTRIGHT`；标题栏按下 `NCLBUTTONDOWN HTCAPTION … 交给系统移动循环` → `SYSCOMMAND 0xF010 (SC_MOVE 系统移动)` → `ENTERSIZEMOVE` → 多次 `MOVING`（窗口随鼠标移动）→ `EXITSIZEMOVE`；右边缘 `SC_SIZE` 缩放循环；双击标题栏 `NCLBUTTONDBLCLK HTCAPTION → 系统最大化/还原` → `SYSCOMMAND 0xF030 (SC_MAXIMIZE)` / `0xF120 (SC_RESTORE)`。`native_drag_trace.txt`：窗口从 `(20,130)` 拖到 `(70,130)`，最终光标-窗口相对位置保持 `(450,16)` 1:1。源码检索 `drag_window` / `StartDrag` 无匹配。 |

---

## 3. 实现要点

### 3.1 弹窗遮罩

- 5 个遮罩（`settings_scrim` / `resize_scrim` / `save_scrim` / `wizard_scrim` / `del_scrim`）统一 `Order::Middle` + `allocate_response(size, Sense::click_and_drag())`，只拦截输入，不触发关闭；弹窗卡片保持 `Order::Foreground`。
- 设置 / 改尺寸 / 另存为 / 删除确认不再处理 `Escape` 关闭；只能点弹窗自身按钮（完成 / 取消 / 保存 / 移到回收站 / 右上角关闭）或引导卡片「跳过 / 下一步」。
- 裁切模式没有单独的退出确认弹窗：底部工具条「取消」直接退出裁切（`crop_02_cancelled`）。

### 3.2 真全屏

- `set_fullscreen(ctx, on)` 发送 `ViewportCommand::Fullscreen(on)`；进入时关闭临时弹出层并提示「已进入全屏 · 按 Esc 退出」。
- 全屏时 `title_bar()` 直接返回（隐藏标题栏）、`toolbar()` 在看图模式返回（隐藏底部工具条与状态行）、`fit_area()` 返回整个窗口矩形（无预留）。
- `fullscreen_esc_allowed()` 要求：全屏 + 看图模式 + 未在文字输入 + 无缩略图画廊 / 右键菜单 / 任何弹窗 / 引导；不满足时 Esc 先交给占用它的浮层（右键菜单 → 先关菜单，再按 Esc 退全屏）。
- Windows 上 `ViewportCommand::Fullscreen` 是无边框整屏（非最大化），窗口覆盖 1920×1080 含任务栏区域。

### 3.3 Delete 删除链路

- `arrow_nav_allowed()` 内 `Key::Delete` → `confirm_delete = Some(path)`；弹窗、右键菜单、画廊、引导、裁切模式均拦截。
- 确认卡片标题「删除到回收站」，正文「「文件名」将移到回收站，需要时可以还原。」，按钮 `取消` / `移到回收站`（危险色主按钮）+ 右上角关闭。
- 确认后调用系统回收站，`scan_dir` 刷新列表并打开下一张（末张切上一张；删空回空态），toast「已移到回收站：文件名」。

### 3.4 画布尺寸变化实时重排 + 瓦片平滑

- 新增 `fit_mode: bool`、`resize_level: Option<u32>`、`last_level: Option<u32>`；所有 Fit 入口统一 `fit_camera()`（`cam = Camera::fit(...)`，`fit_mode = true`），滚轮缩放 / 画布平移 / 小地图点击把 `fit_mode = false`。
- `canvas_ui` 每帧比较 `prev_canvas_size` 与当前 `rect`，调用 `relayout_on_canvas_resize(prev, new)`：
  - fit 模式：立即 `fit_camera()` 重新适应并居中；
  - 手动模式：`offset += (new - old) * 0.5` 保持画布中心对应的图像点不动，再 `clamp_camera_to_canvas()`（该轴图片 ≤ 画布则居中，> 画布则夹在 `[canvas - image, 0]`，不留空白）。
- `render::build_frame(..., hold_level)` 返回 `best_level` / `visible_keys` / `level` / `target_level` / `wanted` / `tiles_needed`：目标级别瓦片未齐且存在旧级别时先用旧级别绘制；`app` 在 `resizing()` 期间锁定 `resize_level`，停止缩放后用 `last_level` 顶替直到目标级别就绪；瓦片请求与 ready 判断改用 `fb.wanted` / `fb.level == fb.target_level`。

### 3.5 低延迟呈现与原生拖动日志

- 呈现配置（`src\main.rs`）：
  - 默认 `fifo`：`PresentMode::Fifo` + `desired_maximum_frame_latency = Some(1)`；
  - `auto`：`AutoNoVsync` + `Some(1)`（本机 Vulkan 支持 Immediate，按 wgpu 回退规则落到 Immediate；无垂直同步，允许撕裂）；
  - `mailbox`：`Mailbox` + `Some(1)`；
  - `fifo-default`：`AutoVsync` + `None`（旧默认配置）。
  - 参数：`--present <模式>` 或环境变量 `PICVIEWER_PRESENT`，命令行优先；未知值写日志并回退默认 `fifo`。
- 原生窗口行为（`src\wndhook.rs`）：`WM_NCHITTEST` 命中标题栏空白区返回 `HTCAPTION`、边缘 6px 返回 `HTLEFT/HTRIGHT/HTTOP/HTBOTTOM` 及四角、按钮区/内容区 `HTCLIENT`；全屏时禁用。系统 `SC_MOVE` / `SC_SIZE` 模态循环接管拖动与缩放；双击由系统 `NCLBUTTONDBLCLK` → `SC_MAXIMIZE` / `SC_RESTORE`（子类过程同时保留自判双击兜底）。不使用 egui `drag_window()` / `ViewportCommand::StartDrag`（源码 grep 无匹配）。
- 诊断日志（默认关闭、零开销）：
  - `PICVIEWER_WND_LOG=<文件>`：`NCHITTEST` 命中结果、`NCLBUTTONDOWN`、`NCLBUTTONDBLCLK`、`SYSCOMMAND`、`ENTERSIZEMOVE` / `MOVING` / `EXITSIZEMOVE`；
  - `PICVIEWER_LATENCY_LOG=<文件>`：每 500ms 写帧数、fps、平均 / 最大帧间隔、鼠标消息排队延迟与分档计数；
  - 默认启动写 `%TEMP%\simplepicviewer.log` 的 `[present]` 与 `[gpu]` 行。

---

## 4. 实测数据（release exe）

### 4.1 四种呈现模式对比（`scripts\latency_probe.ps1`，两轮）

测量方法：窗口 `1400×900 @ (20,130)`；`timeBeginPeriod(1)`；每 4ms `SetCursorPos` 抖动画布中心 3s（steady），再在标题栏 `(520,16)` 做原生拖动 2s（每 4ms 相对移动 1px，前 1s 右移、后 1s 左移回到原位，峰值位移 139–141px）；应用每 500ms 写帧日志；CPU 用进程 `TotalProcessorTime` 差值。原始日志在 `docs\shots\第七阶段\latency\`。

| 模式 | 稳态帧率（中位，范围） | 稳态平均帧间隔 | steady CPU / 3s | 拖动阶段帧率（中位） | 拖动 CPU / 2s | 单核占用（拖动） | MOVING 消息数 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `fifo`（默认，Fifo+1） | 62.9–63.0 fps（59–67） | 16.19–16.20 ms | 312–438 ms | 30.5 fps（29–43） | 250–359 ms | 12.5–18% | 58–59 |
| `auto`（AutoNoVsync+1） | 129.8–129.9 fps（120–130） | 7.77–7.87 ms | 531–562 ms | 553–566 fps（420–579） | 1953–2047 ms | 98–102% | 282 |
| `mailbox`（Mailbox+1） | 124.0–129.8 fps（118–130） | 7.84–8.00 ms | 547–578 ms | 545–553 fps（413–572） | 1922–2000 ms | 96–100% | 282 |
| `fifo-default`（AutoVsync，旧默认） | 61.0 fps（57–73） | 16.16–16.18 ms | 344–453 ms | 30.5 fps（27–46） | 234–250 ms | 12% | 50–51 |

- 空闲 CPU：8 次运行 `idle1=0ms`、`idle2=0ms`。
- 鼠标消息排队延迟（steady，4ms 高频移动）：四种模式 97–98% 的消息 ≤2ms，2–3% 落在 10–16ms，0% >16ms，`msg_max` 均 16ms；`msg_avg` 0.51–1.70ms（fifo 0.92–1.09ms，auto 0.51–0.88ms，fifo-default 0.89–1.70ms）。
- 结论：`AutoNoVsync`（本机 Vulkan → Immediate）与 `Mailbox` 稳态帧率约 125–130fps、消息平均延迟低 0.2–0.5ms，但在系统原生移动循环中跑满 ~550fps，2s 拖动消耗约 1 个 CPU 核，属明显空转；`Fifo+1` 稳态 63fps、拖动时 CPU 0.25–0.36 核秒，帧间隔 16.2ms 且消息延迟分档与 auto/mailbox 基本相同。自动截图无法判定撕裂，Immediate 模式本身允许撕裂。因此默认采用 `fifo`（Fifo + `desired_maximum_frame_latency=Some(1)`），保留 `--present auto|mailbox|fifo-default` 与 `PICVIEWER_PRESENT` 回退。

### 4.2 原生拖动 / 命中日志（`wnd_native_release.txt`、`native_drag_trace.txt`）

```
NCHITTEST client=(1176,16) -> HTCLIENT title_h=32 drag_right=1150      # 齿轮按钮：未命中 HTCAPTION
NCHITTEST client=(500,466) -> HTCLIENT ...                            # 画布：未命中
NCHITTEST client=(450,16) -> HTCAPTION ...                            # 标题栏空白：命中
NCLBUTTONDOWN HTCAPTION screen=(470,146) dbl=0 -> 交给系统移动循环
SYSCOMMAND 0xF010 (SC_MOVE 系统移动)
ENTERSIZEMOVE (系统移动/缩放模态循环)
MOVING rect=(22,130)-(1422,1030) ... → (70,130)-(1470,1030) 1400x900
EXITSIZEMOVE
NCHITTEST client=(1398,450) -> HTRIGHT ...                            # 右边缘：缩放命中
SYSCOMMAND 0xF000 (SC_SIZE 系统缩放) → ENTERSIZEMOVE → EXITSIZEMOVE
NCLBUTTONDBLCLK HTCAPTION -> 系统最大化/还原
SYSCOMMAND 0xF030 (SC_MAXIMIZE 最大化) → 窗口 1936×1056 zoom=True
NCLBUTTONDBLCLK HTCAPTION -> 系统最大化/还原
SYSCOMMAND 0xF120 (SC_RESTORE 还原) → 窗口 1390×900 @ (70,130)
```

`native_drag_trace.txt`：`TRACE k=1/20 cursor=(472,146) win=(22,130) delta=(450,16)` → `k=20/20 cursor=(520,146) win=(65,130) delta=(455,16)` → `STEP 3 rect=(70,130)-(1470,1030)`（窗口随光标同步移动 50px，最终相对位置 `(450,16)`）；右边缘拖动 `1398→1378` 后宽度 `1400→1390`；双击 `zoom=True`、再双击还原 `zoom=False`。

### 4.3 截图验证

| 场景 | 截图 |
| --- | --- |
| 设置：点遮罩 / Esc 后仍打开、可切外观页、完成关闭 | `mask_01`–`mask_04` |
| 改尺寸：遮罩/Esc 后仍打开、取消关闭 | `mask_05`、`mask_06` |
| 另存为：遮罩/Esc 后仍打开、取消关闭 | `mask_07`、`mask_08` |
| 裁切「保存副本」弹窗：遮罩/Esc 后仍打开 | `mask_09`、`mask_10` |
| 删除确认：遮罩/Esc 后仍打开、取消关闭且图片未动 | `mask_13`、`mask_14` |
| 首次引导：点遮罩 / Esc / 拖动遮罩均保持打开，点「跳过」关闭 | `wizard_01`–`wizard_05` |
| 裁切「取消」直接退出裁切（无退出确认弹窗） | `crop_01_enter`、`crop_02_cancelled` |
| 真全屏：进入 / 切下一张 / 滚轮缩放 / 右键菜单 / Esc 关菜单 / Esc 退出恢复 | `fs_01`–`fs_07` |
| Delete：多图确认 → 遮罩/Esc 不关闭 → 移到回收站切下一张 | `del_01`–`del_05` |
| Delete：单图确认 → 移到回收站回空态 | `single_01`–`single_03` |
| Delete 不误触发：右键菜单打开 / 设置打开 | `del_menu_after_del`、`del_settings_no_dialog` |
| 适应模式：缩放 / 最大化 / 还原实时重排居中 | `layout_01`–`layout_04` |
| 手动缩放：先放大再缩窄、缩矮夹回画布，按 0 refit 居中 | `manual_01`–`manual_04` |
| 原生拖动后窗口状态 | `native_after_drag` |

补充：`wizard` 截图后已恢复 `%APPDATA%\SimplePicViewer\settings.json` 的 `first_run_done=true`；`del_test2` 中 `d1.png`、`del_single2` 中 `only1.png` 已实际移入回收站。

### 4.4 单测与构建

- `cargo test --bin SimplePicViewer`：5 passed（`saveas_default_format_follows_original`、`crop_clamps_to_bounds`、`rotate_twice_returns_original_dims`、`resample_nearest_keeps_size_when_equal`、`roundtrip_all_formats`）。
- `cargo build --release --bin SimplePicViewer` 成功；`dist\SimplePicViewer.exe` 与该 release 输出 SHA-256 一致。
- `docs\UI_LAYOUT.md` 与 `dist\使用说明.txt` 已补充呈现模式、回退参数与诊断环境变量说明。

---

## 5. 截图索引（公网）

| 文件 | 链接 |
| --- | --- |
| `SimplePicViewer.exe` | https://aka.doubaocdn.com/s/RJOy9UR1g2 |
| `mask_01_settings_after_mask.png` | https://aka.doubaocdn.com/s/ERYkgQRagc |
| `mask_02_settings_tab_appearance.png` | https://aka.doubaocdn.com/s/1xp8p82SJv |
| `mask_03_settings_after_esc.png` | https://aka.doubaocdn.com/s/SfU5dEn8wj |
| `mask_04_settings_closed_by_done.png` | https://aka.doubaocdn.com/s/IGUWhiNuZK |
| `mask_05_resize_still_open.png` | https://aka.doubaocdn.com/s/MDxjMqSWLo |
| `mask_06_resize_closed_by_cancel.png` | https://aka.doubaocdn.com/s/EY3gYiOihB |
| `mask_07_saveas_still_open.png` | https://aka.doubaocdn.com/s/sAyozbEqfj |
| `mask_08_saveas_closed_by_cancel.png` | https://aka.doubaocdn.com/s/OLPDJBSQa2 |
| `mask_09_crop_save_open.png` | https://aka.doubaocdn.com/s/xRVmUAjb0b |
| `mask_10_crop_save_after_mask_esc.png` | https://aka.doubaocdn.com/s/hQHKM8u2s6 |
| `mask_13_delete_still_open.png` | https://aka.doubaocdn.com/s/g1NM2q9ARQ |
| `mask_14_delete_closed_by_cancel.png` | https://aka.doubaocdn.com/s/bbh7sLgVZD |
| `crop_01_enter.png` | https://aka.doubaocdn.com/s/A9roS4cCt2 |
| `crop_02_cancelled.png` | https://aka.doubaocdn.com/s/ZTZ5TKlSUQ |
| `fs_01_before.png` | https://aka.doubaocdn.com/s/qVO7HqaJOi |
| `fs_02_full.png` | https://aka.doubaocdn.com/s/sNQgGcfhC0 |
| `fs_03_next.png` | https://aka.doubaocdn.com/s/3ZuUrpmA2x |
| `fs_04_zoom.png` | https://aka.doubaocdn.com/s/uAIT6AsoGd |
| `fs_05_menu.png` | https://aka.doubaocdn.com/s/rifeN429Ei |
| `fs_06_menu_closed.png` | https://aka.doubaocdn.com/s/PgJedXMUmf |
| `fs_07_after_esc.png` | https://aka.doubaocdn.com/s/IxQtrU5KeN |
| `del_01_before.png` | https://aka.doubaocdn.com/s/0DS0bYTU29 |
| `del_02_confirm.png` | https://aka.doubaocdn.com/s/Ze0AlpQAQz |
| `del_03_after_mask.png` | https://aka.doubaocdn.com/s/UtSRKoTmvm |
| `del_04_after_esc.png` | https://aka.doubaocdn.com/s/NdzdCURdxd |
| `del_05_next.png` | https://aka.doubaocdn.com/s/kKVjpaHoZa |
| `del_menu_after_del.png` | https://aka.doubaocdn.com/s/wRQ2kKMojh |
| `del_settings_no_dialog.png` | https://aka.doubaocdn.com/s/4UHOU1Fsg4 |
| `single_01_before.png` | https://aka.doubaocdn.com/s/ZVhUEoTv33 |
| `single_02_confirm.png` | https://aka.doubaocdn.com/s/mdeQJfpBV5 |
| `single_03_empty.png` | https://aka.doubaocdn.com/s/EiVnjbFaE8 |
| `wizard_01_open.png` | https://aka.doubaocdn.com/s/W0ZvndKNxV |
| `wizard_02_after_mask.png` | https://aka.doubaocdn.com/s/Um0kz0IVlr |
| `wizard_03_after_esc.png` | https://aka.doubaocdn.com/s/VNDXrhVnY2 |
| `wizard_04_after_drag.png` | https://aka.doubaocdn.com/s/RDR8zO2WL3 |
| `wizard_05_skipped.png` | https://aka.doubaocdn.com/s/6pedV4cnjW |
| `layout_01_before.png` | https://aka.doubaocdn.com/s/RCfbbD7LvP |
| `layout_02_shrunk.png` | https://aka.doubaocdn.com/s/9YJ9QJVFFE |
| `layout_03_max.png` | https://aka.doubaocdn.com/s/5a71pv5b3r |
| `layout_04_restored.png` | https://aka.doubaocdn.com/s/6oVwY7J0yB |
| `manual_01_zoomed.png` | https://aka.doubaocdn.com/s/xu0QoUJZr8 |
| `manual_02_shrunk.png` | https://aka.doubaocdn.com/s/WUvCPqpdFo |
| `manual_03_shrunk_h.png` | https://aka.doubaocdn.com/s/j3plUpBcer |
| `manual_04_key0.png` | https://aka.doubaocdn.com/s/tdlfEppO4C |
| `native_after_drag.png` | https://aka.doubaocdn.com/s/5OWBQSVfGo |

---

## 6. 说明

- 全屏截图的右侧被系统里另一个置顶窗口「AI工具控鼠标助手」浮层遮挡，属外部窗口，与本程序无关；全屏窗口本身为 1920×1080 铺满。
- 全屏时原生拖动与边缘缩放命中关闭；退出全屏恢复窗口位置、尺寸、标题栏、工具条、状态行。
- `auto` 模式在本机走 Vulkan Immediate，作为可选的关闭垂直同步方案保留；若需要验证撕裂或更低帧间隔，可用 `--present auto` 或设置 `PICVIEWER_PRESENT=auto` 启动。
- 界面文案与使用说明只写功能提示，不含阶段、进度或变更痕迹描述。