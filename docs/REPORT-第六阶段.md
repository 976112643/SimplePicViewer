# 简单图片查看器 · 第六阶段报告（原生拖动缩放 / 弹窗遮罩修复 / 输出格式跟随原图 / 边缘浮动切图箭头 / 空态精简）

采样机器：QUANWPC（Xeon E5-2650 / 32GB / GTX 1650·DX12 / 1920×1080 屏幕，系统应用主题为浅色）
构建：`rustc 1.101.0 x86_64-pc-windows-msvc`，`cargo build --release`（lto=fat / codegen-units=1 / strip）
基线提交：`9d2e84f`（第五阶段）
采集日期：2026-12-28
验证用构建：`dist\SimplePicViewer.exe`（与 `_target\release\SimplePicViewer.exe` 同一文件，SHA-256 一致），全部截图由该 exe 真实窗口驱动（`scripts\p6_probe.ps1`，Win32 鼠标键盘事件 + `CopyFromScreen`）。

---

## 1. 交付物

| 项 | 值 |
| --- | --- |
| 可执行文件 | `E:\0Projects\rust_projects\picviewer\dist\SimplePicViewer.exe` |
| 体积 | 13,144,064 字节（≈12.53 MiB） |
| SHA-256 | `E5A59B6F9E9BDD2CA37BE90556704C84450A41FB08BCF9A0F5AE4E3B8E52877F` |
| 公网下载 | https://aka.doubaocdn.com/s/aDZpE1p82c |

`dist\` 目录结构不变：`SimplePicViewer.exe`、`使用说明.txt`（已同步）、`plugins\svg_decoder\`。

---

## 2. 需求对照

| # | 需求 | 状态 | 关键证据 |
| --- | --- | --- | --- |
| ① | 看图界面左右边缘居中浮动圆形箭头：默认隐藏、指针移到左/右边缘淡入、点击循环切图、单图隐藏、不干扰图片点击/拖动/缩放 | 已完成并实测 | `final_01`–`final_06`；实测左箭头点击 1/14→14/14（循环），右箭头 1/14→2/14；单图 1/1 悬停左边缘无箭头、底部上/下一张置灰；滚轮停在箭头圆上 35%→42%；从边缘热区圆外拖动可正常平移画布 |
| ② | 修复弹窗点遮罩后整窗变灰卡死（设置/裁切/改尺寸/另存为/删除确认均验）；另存为/裁切导出/改尺寸导出默认格式跟随原图（PNG→PNG、JPG→JPG、WebP→WebP，不支持回退 PNG，下拉可改） | 已修复并实测 | 旧版复现 `old_grey.png`；新版 `final_08`–`final_10`、`final_17`、`final_18`；格式 `final_11`–`final_16`；单测 `app::phase6_tests::saveas_default_format_follows_original` 通过 |
| ③ | 窗口拖动改为系统原生拖动/缩放（WM_NCHITTEST→HTCAPTION / HTLEFT 等，排除标题栏按钮区，双击标题栏最大化/还原，自绘标题栏外观不变） | 已完成并实测 | `p6_release_native2.txt`（16 步拖动 delta 恒为 `(420,16)` 1:1 跟手；双击标题栏 → 1936×1056 最大化、再双击还原 1400×900；拖右边缘 x 1397→1348 窗口宽 1400→1351）；`p6_native_max.png`、`p6_native_after.png`、`p6_native_settings.png`、`p6_native_settings_closed.png` |
| ④ | 空态去掉底部工具条上方「没有打开图片」状态行，只保留中央「打开图片」按钮 + 拖拽提示 | 已完成并实测 | `final_07_empty_state.png`（空态底部仅工具条，无状态行） |

---

## 3. 根因与实现

### 3.1 弹窗遮罩灰态

- 现象：设置等弹窗打开时，在遮罩上按下或做小拖动，弹窗整体被压暗且无法操作（`old_grey.png`，第五阶段 exe 复现）。
- 根因：egui 0.29 `Context::run` 会把被按下的 Area `move_to_top`；遮罩与弹窗卡片同为 `Order::Foreground`，遮罩被按下后抬到弹窗之上，拦截全部输入。
- 修复：5 个遮罩（`settings_scrim` / `resize_scrim` / `save_scrim` / `wizard_scrim` / `del_scrim`）改用 `Order::Middle`，弹窗卡片保持 `Order::Foreground`。
- 验证：在遮罩上拖动后弹窗仍为正常亮度（`final_08`），随后点「外观」正常切页（`final_09`），点遮罩正常关闭（`final_10`）；删除确认弹窗点遮罩关闭且图片未删除（`final_17` → `final_18`）。

### 3.2 另存为默认格式跟随原图

- 新增 `fn default_save_fmt(ext: &str) -> usize`：`jpeg/jfif/jpe → jpg`、`tiff → tif`，其余在 `encode::WRITE_EXTS` 内取同格式，不在可写出格式内回退 `png`；`open_saveas` 取 `doc.path.extension()` 初始化格式。
- 裁切「保存副本」与改尺寸「另存为…」共用同一弹窗，默认格式规则一致；格式下拉可随时修改，文件扩展名联动。

| 原图 | 另存为默认格式 | 截图 |
| --- | --- | --- |
| `src_1200x800.png` | PNG | `final_11_saveas_default_png.png` |
| `01_01_山谷.jpg` | JPG | `final_12_saveas_default_jpg.png` |
| `23_fmt_webp.webp` | WEBP | `final_13_saveas_default_webp.png` |
| `24_vec.svg`（非可写出格式） | 回退 PNG | `final_14b_saveas_svg_fallback_png.png` |
| PNG 原图手动下拉切 JPG | JPG（质量滑块 / EXIF / ICC 出现，扩展名 `.jpg`） | `final_14_saveas_manual_jpg.png` |
| 改尺寸 →「另存为…」 | PNG | `final_15_resize_saveas_default_png.png` |
| 裁切 →「保存副本」 | PNG（1008×672） | `final_16_crop_saveas_default_png.png` |

- 真实写出验证：PNG 原图默认保存写出 `src_1200x800_copy.png`，Pillow 读回 1200×800 PNG 正常；JPG→JPG、WebP→WebP、GIF→GIF、BMP→BMP 均确认。

### 3.3 原生窗口拖动 / 缩放 / 双击最大化

- 新增 `src\wndhook.rs`：`App::new` 用 `cc.window_handle()` 取 HWND 并 `SetWindowLongPtrW(GWLP_WNDPROC)` 子类化。
  - `WM_NCHITTEST`：非最大化时四边/四角 6 逻辑像素返回 `HTLEFT/HTRIGHT/HTTOP/HTBOTTOM` 及四角；`y < 标题栏高` 且 `x < 拖动区右边界`（`title_bar()` 每帧记录剩余空白区右边界，排除按钮组）返回 `HTCAPTION`；其余 `HTCLIENT`；全屏时关闭命中。
  - 双击标题栏：winit 窗口类无 `CS_DBLCLKS`，在子类过程里按系统 `GetDoubleClickTime` / `SM_CXDOUBLECLK` / `SM_CYDOUBLECLK` 自判 `WM_NCLBUTTONDOWN(HTCAPTION)` 两次按下，发送 `SC_MAXIMIZE` / `SC_RESTORE`。
  - 标题栏去掉 `ViewportCommand::StartDrag`，最大化按钮改读 `IsZoomed()` 同步系统状态；自绘标题栏外观不变。
  - `Cargo.toml` 新增 `raw-window-handle = "0.6"`。

### 3.4 左右边缘浮动切图箭头

- `app.rs` 新增 `NAV_BTN_D = 44`、`NAV_BTN_MARGIN = 14`、`NAV_ZONE_W = 84`、`with_alpha` 与 `edge_nav()`：
  - 显示条件：看图态、同目录多于 1 张、无弹窗/引导；指针进入画布左/右边缘 84px 热区时 `animate_bool_with_time(…, 0.14)` 淡入，离开淡出。
  - 左右各一个 `Area`（`Order::Middle`，44×44，`Sense::click()`）：圆形阴影 + 底 + 1px 描边 + 手绘 ←/→ 箭头；悬停混色 + 手形光标；点击 `next(-1)` / `next(1)`。
  - `canvas_ui` 滚轮缩放条件包含 `over_nav`（指针在箭头圆上）仍缩放画布；圆外按画布拖动平移。

### 3.5 空态去掉状态行

- `toolbar()` 中 `Area("status_line")` 整块包入 `if has_doc`；空态不创建状态行，底部只保留工具条。

---

## 4. 实测记录（release exe）

### 4.1 原生拖动 / 双击 / 缩放（`p6_release_native2.txt`）

```
START rect=(20,130)-(1420,1030) 1400x900 pid=8564
  TRACE k=1/16  cursor=(445,149) win=(25,133)  delta=(420,16)
  TRACE k=8/16  ...                              delta=(420,16)
  TRACE k=16/16 cursor=(539,196) win=(119,180) delta=(420,16)
STEP 1 [d:420:16:520:66:16:16] rect=(119,180)-(1519,1080) 1400x900 zoom=False
STEP 2 [l:1176:16]              rect=(119,180)-(1519,1080) 1400x900 zoom=False   （拖后点齿轮弹设置，窗口未动）
STEP 4 [l:80:760]               （点空白遮罩关闭设置）
STEP 6 [dbl:500:16]             rect=(-8,-8)-(1928,1048) 1936x1056 zoom=True     （双击标题栏最大化）
STEP 8 [dbl:500:16]             rect=(119,180)-(1519,1080) 1400x900 zoom=False   （再双击还原）
STEP 9 [d:1397:450:1337:450:12:16] rect=(119,180)-(1470,1080) 1351x900           （拖右边缘 -49 → 宽 -49）
```

另测：标题栏按钮区 hit test 返回 `HTCLIENT`（1），点齿轮不误拖；最大化按钮 `(1320,16)` → 最大化，再点 `(1846,16)` → 还原；全屏 `(1222,16)` 进 1920×1080@(0,0)，全屏内退出 `(1738,16)` 回 1400×900。

### 4.2 浮动箭头与画布交互

| 场景 | 操作 | 结果 | 截图 |
| --- | --- | --- | --- |
| 指针居中 | `m:700:450` | 无箭头 | `final_03_view_arrows_hidden.png` |
| 悬停左边缘 | `m:40:466` | 左箭头淡入 | `final_01_view_arrows_hover_left.png` |
| 悬停右边缘 | `m:1360:466` | 右箭头淡入 | `final_02_view_arrows_hover_right.png` |
| 点击左箭头 | `l:36:466` | 1/14 → 14/14（循环） | `final_04_arrows_click_prev_wrap.png` |
| 点击右箭头 | `l:1364:466` | 1/14 → 2/14 | `final_05_arrows_click_next.png` |
| 单图 | 悬停左边缘 | 无箭头，底部上/下一张置灰 | `final_06_single_no_arrows.png` |

补充：滚轮停在箭头圆上缩放 35%→42%；从 `(75,466)`（边缘热区内、圆外）拖动画布正常平移；全屏态左箭头可见。

### 4.3 单测与构建

- `cargo test --bin SimplePicViewer saveas_default_format_follows_original`：1 passed；`cargo test` 全通过。
- `cargo check --bin SimplePicViewer` 仅既有无关 warning。

---

## 5. 截图索引（公网）

| 文件 | 链接 |
| --- | --- |
| `final_01_view_arrows_hover_left.png` | https://aka.doubaocdn.com/s/SZb2AtXGZA |
| `final_02_view_arrows_hover_right.png` | https://aka.doubaocdn.com/s/sJCLCUoTF1 |
| `final_03_view_arrows_hidden.png` | https://aka.doubaocdn.com/s/vUeS4Ujq6E |
| `final_04_arrows_click_prev_wrap.png` | https://aka.doubaocdn.com/s/gurKv7ml2G |
| `final_05_arrows_click_next.png` | https://aka.doubaocdn.com/s/aCURhW0EA4 |
| `final_06_single_no_arrows.png` | https://aka.doubaocdn.com/s/OoiVmFQarz |
| `final_07_empty_state.png` | https://aka.doubaocdn.com/s/aMiKSEjv3P |
| `final_08_settings_after_drag_outside.png` | https://aka.doubaocdn.com/s/bD8KeSyitY |
| `final_09_settings_still_usable.png` | https://aka.doubaocdn.com/s/VWuCXcyn5z |
| `final_10_settings_closed_by_scrim.png` | https://aka.doubaocdn.com/s/V2SFWFMkeJ |
| `final_11_saveas_default_png.png` | https://aka.doubaocdn.com/s/wvPUzg1TpN |
| `final_12_saveas_default_jpg.png` | https://aka.doubaocdn.com/s/LZRzks180I |
| `final_13_saveas_default_webp.png` | https://aka.doubaocdn.com/s/gFgttJ4DUh |
| `final_14_saveas_manual_jpg.png` | https://aka.doubaocdn.com/s/MbP7VxfFIU |
| `final_14b_saveas_svg_fallback_png.png` | https://aka.doubaocdn.com/s/MHVs7OClfr |
| `final_15_resize_saveas_default_png.png` | https://aka.doubaocdn.com/s/chTdRFb9aQ |
| `final_16_crop_saveas_default_png.png` | https://aka.doubaocdn.com/s/3gM0NBFMU8 |
| `final_17_delete_confirm_open.png` | https://aka.doubaocdn.com/s/phAsy984V1 |
| `final_18_delete_scrim_closed.png` | https://aka.doubaocdn.com/s/CpxMTHrTOd |
| `p6_native_max.png` | https://aka.doubaocdn.com/s/1VTAPeLvK9 |
| `p6_native_after.png` | https://aka.doubaocdn.com/s/1dUC8HTxXS |
| `p6_native_settings.png` | https://aka.doubaocdn.com/s/VRl4flurle |
| `p6_native_settings_closed.png` | https://aka.doubaocdn.com/s/VSLkeiiHup |
| `old_grey.png`（第五阶段旧版复现） | https://aka.doubaocdn.com/s/XVP78BMANw |

---

## 6. 说明

- 全屏（标题栏全屏按钮）时关闭原生拖动/边缘命中；最大化/还原按钮状态与系统窗口状态一致。
- 弹窗打开时，标题栏拖动区仍可原生拖动窗口；按钮区与内容区归 egui。
- 界面与使用说明只写功能提示，不含阶段/进度/变更痕迹描述。