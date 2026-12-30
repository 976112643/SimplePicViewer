# SimplePicViewer · P2 WIC 区域/缩放解码能力验证报告

- 日期：2026-12-31
- 验证对象：WIC `IWICBitmapSourceTransform`、`IWICFormatConverter` 区域拷贝、`IWICBitmapScaler` 缩放路径
- 测试图片：`E:\0Projects\杂项\big-image-test\originals\` 下 3 张 JPEG + 3 张 PNG
- 探针工程：`E:\0Projects\rust_projects\picviewer\_deltest\wic_probe\`（独立 `Cargo.toml` + 空 `[workspace]`，仅使用已缓存的 `windows 0.58.0`，未改动主工程 `src/`、`Cargo.toml`、`docs/大图加载内存优化方案.md`、`dist/`）
- 采样机器：QUANWPC（Xeon E5-2650 8C16T / 32 GB RAM / Windows，`rustc 1.101.0`）
- 原始日志与汇总：
  - JPEG：`_deltest\wic_probe\results\jpeg\`（24 条命令日志 + `_summary.md` + `_manifest.csv`）
  - PNG：`_deltest\wic_probe\results\png\`（24 条命令日志 + `summary.md`）

---

## 1. 结论摘要

| 问题 | 结论 |
|---|---|
| JPEG 是否支持 `IWICBitmapSourceTransform` | **支持**（QueryInterface 成功）。`GetClosestSize` 仅支持 1/1、1/2、1/4、1/8 四档（另有 1/16 及任意尺寸请求会吸附到最近档位），高/宽按 MCU 对齐取整（01 的 1/4 请求 5000×5866 → 返回 5000×5867，1/8 请求 2500×2933 → 2500×2934）。`GetClosestPixelFormat(BGRA)` 直接返回 **BGRA**，可原生输出 BGRA8。仅支持 `Rotate0`，旋转/翻转全部不支持。 |
| JPEG 区域/缩放解码是否可用 | **API 可用且结果正确**（`verify` 校验：1/8 缩放区域拷贝与整张 1/8 缩放图裁剪同矩形 **逐字节一致**）。内存确实下降：每块只占瓦片输出缓冲（512×512 BGRA = 1 MB，进程峰值增量约 1.1–1.7 MB），不再整图分配。 |
| JPEG 是否真正“按需区域解码” | **内存上不是整图解码，CPU 上仍是从头顺序扫描**：每次 `CopyPixels` 都重新从文件头流式解码到目标行，调用之间不缓存。同一张图 4 块分散瓦片：顶排 40–360 ms，底排 155–2450 ms（01 底排约 1.9–2.5 s/块，接近整图解码耗时）。4 块合计 ≈ 甚至超过整图解码一次。 |
| PNG 是否支持区域/缩放解码 | QueryInterface **支持**，但 **不支持任何缩放**（任意尺寸请求 `GetClosestSize` 都返回原图尺寸）；`GetClosestPixelFormat` 永远只返回 **BGR24**，直接请求 BGRA 的 `CopyPixels` 报 `E_INVALIDARG (0x80070057)`；仅支持 `Rotate0`。原生尺寸下的矩形拷贝（`transform.CopyPixels` 或 `FormatConverter.CopyPixels`）可用且结果正确（校验与整张裁剪逐字节一致），内存仅 0.8–1.3 MB，但同样是**自顶向下流式解码**：顶排 130–209 ms，底排 1.48–2.34 s（≈ 整图解码时间）。 |
| BitmapScaler 缩放路径 | PNG 与 JPEG 均可流式缩放到 1/8，**不分配整图缓冲**：PNG 峰值增量 1.8–3.0 MB，JPEG 01 为 28.1 MB（几乎全是 1/8 输出缓冲本身）。耗时 ≈ 整图解码一次（PNG 2.0–2.6 s，JPEG 01 2.3 s），适合生成低分辨率代理图，不适合交互式逐瓦片调用。 |
| WIC 内部是否会额外分配整图缓冲 | **未观察到**。整图 `fullconv` 的峰值提交 = 输出缓冲 + 仅 0.3–4.0 MB（JPEG 01: 1790.3 MB 缓冲 / 1794.3 MB 增量；PNG 04: 168.8 / 169.1）。WIC 的 JPEG/PNG 解码器 `CopyPixels` 是流式输出，大头始终是调用方自己的输出缓冲。 |
| P2 建议 | **不采用“按需 WIC 区域瓦片”作为交互数据源**（无跨调用缓存，底部瓦片每次 0.2–2.5 s，随机访问体验不可接受，且 PNG 不缩放、不给 BGRA）。建议 P2 走：**1/8（或按视口）代理图秒开 + 后台沿用 P0/P1 整图映射解码 + 持久化 512×512 瓦片金字塔缓存**；需要跨格式真随机访问时再评估 libvips 等专用库。 |

---

## 2. 验证方法与口径

- **每个测量命令都是全新进程**，用 `K32GetProcessMemoryInfo(PROCESS_MEMORY_COUNTERS_EX)` 读取：
  - `delta_peak_commit_mb` = `PeakPagefileUsage` 峰值提交增量（相对打开解码器+转换器初始化完成后）
  - `delta_peak_ws_mb` = `PeakWorkingSetSize` 峰值工作集增量
  - 这两个是进程级计数，不受同机其他进程并发影响；耗时单位 ms。
- 测试图编码特征（自行解析文件头确认）：
  - 01 / 02 / 03 JPEG：均为 **SOF0 baseline、8-bit、3 分量**（02/03 的 SOF 前有约 5 MB 的 APP2 元数据段）。
  - 04 / 05 / 06 PNG：均为 **8-bit RGB（colortype=2）、无 alpha、非隔行**。
- 区域/缩放测试使用 `IWICBitmapSourceTransform`：
  - 先用 `GetClosestSize(reqW, reqH)` 得到整张缩放尺寸 `(sw, sh)`，再用 `(sw, sh)` 作为 `uiWidth/uiHeight` 调用 `CopyPixels`；`prc` 为**缩放后坐标系**中的裁剪矩形（WIC 约定先缩放后裁剪）。
  - 4 块瓦片测试：512×512，`reps=4`，自动分散到整张缩放图的左上 / 右上 / 左下 / 右下四角，日志中记录每块的实际 rect。
- 计时说明：JPEG 与 PNG 两批测量任务并行执行，计时可能受并发波动；报告中的 4 个关键用例（JPEG 01 fullconv / JPEG 01 xform 1/8 四瓦片 / PNG 04 fullconv / PNG 04 xform 四瓦片）已串行复测，结果与批量测量一致（差异约 5–10%），结论不受影响。

探针子命令（源码见 `_deltest\wic_probe\src\main.rs`，可复现）：

```text
wic_probe info    <file>
wic_probe fullconv <file>                                  # 当前主流程：Converter 整图 BGRA8 拷贝
wic_probe convrect <file> <x> <y> <w> <h>                  # Converter 直接按矩形输出 BGRA8
wic_probe xform   <file> <rx> <ry> <rw> <rh> <reqW> <reqH> [fmt] [reps]   # rw=rh=0 为整张 closest 缩放拷贝
wic_probe scaler  <file> <dw> <dh>                         # BitmapScaler(Fant)+Converter
wic_probe verify  <file> <rx> <ry> <rw> <rh> <reqW> <reqH> [fmt]  # 区域结果 vs 整张裁剪逐字节比对
```

---

## 3. 能力探测结果（info）

| 项 | 01 JPEG | 02 JPEG | 03 JPEG | 04 PNG | 05 PNG | 06 PNG |
|---|---|---|---|---|---|---|
| 尺寸 | 20000×23466 | 11904×5952 | 11904×5952 | 7680×5760 | 6720×4416 | 4992×7680 |
| 像素量 | 469.32 MP | 70.85 MP | 70.85 MP | 44.24 MP | 29.68 MP | 38.34 MP |
| 原生像素格式 | BGR24 | BGR24 | BGR24 | BGR24 | BGR24 | BGR24 |
| QI `IWICBitmapSourceTransform` | YES | YES | YES | YES | YES | YES |
| `GetClosestPixelFormat(BGRA)` | BGRA | BGRA | BGRA | BGR24 | BGR24 | BGR24 |
| `GetClosestPixelFormat(BGR24)` | BGR24 | BGR24 | BGR24 | BGR24 | BGR24 | BGR24 |
| 支持缩放 | 1/1、1/2、1/4、1/8 | 同左 | 同左 | 无（始终原图） | 无 | 无 |
| Rotate0 / 90 / 180 / 270 / FlipH / FlipV | T / F / F / F / F / F | 同左 | 同左 | 同左 | 同左 | 同左 |

`GetClosestSize` 实测取整规律：

- **01 JPEG**：orig 20000×23466；half 10000×11733；quarter 请求 5000×5866 → **5000×5867**；eighth 请求 2500×2933 → **2500×2934**；sixteenth 回退到 1/8（2500×2934）；third 回退到 1/2；512×512 → 1/8；1024×1024 → 1/4；2048×2048 → 1/2；4096×4096 → 1/1。
- **02 / 03 JPEG**：1/1 11904×5952；1/2 5952×2976；1/4 2976×1488；1/8 1488×744（整除精确）；sixteenth 回退到 1/8；512×512 → 1/8；1024×1024 → 1/4；2048×2048 → 1/2。
- **PNG（04/05/06）**：half / quarter / eighth / third / 512 / 1024 / 2048 / 4096 请求全部返回原图尺寸（scale = 1.0）；请求 BGRA 时 `CopyPixels` 报 `参数错误。 (0x80070057)`（`E_INVALIDARG`），探针提示需回退 `BGR24`。

> 推论：JPEG 不能直接获得任意目标尺寸（只有 1/1、1/2、1/4、1/8 四档，且尺寸会取整到偶数/MCU 对齐）；若要做任意缩放档位，需要在返回的缩放图上再做一次下采样。PNG 只能原尺寸取块，缩放必须另走 BitmapScaler 或应用侧盒式缩放。

---

## 4. 整图基线：当前主流程 `fullconv`（Converter → BGRA8 整图）

| ID | buf_mb | open_ms | alloc_ms | copy_ms | total_ms | delta_peak_commit_mb | delta_peak_ws_mb | 缓冲外内部开销¹ |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 01 JPEG | 1790.3 | 21.2 | 850.5 | 4603.6 | 5475.4 | 1794.3 | 1790.9 | ≈ 4.0 MB |
| 02 JPEG | 270.3 | 33.4 | 86.3 | 471.5 | 591.3 | 271.2 | 270.8 | ≈ 0.9 MB |
| 03 JPEG | 270.3 | 42.5 | 116.2 | 874.2 | 1033.0 | 271.2 | 270.8 | ≈ 0.9 MB |
| 04 PNG | 168.8 | 20.6 | 61.8* | 2273.3 | 2355.3 | 169.1 | 169.0 | ≈ 0.3 MB |
| 05 PNG | 113.2 | — | — | 1653.0 | 1710.6 | 113.5 | 113.4 | ≈ 0.3 MB |
| 06 PNG | 146.2 | — | — | 1946.3 | 2017.4 | 146.6 | 146.5 | ≈ 0.4 MB |

¹ `delta_peak_commit_mb − buf_mb`。说明 WIC JPEG/PNG 解码内部几乎不额外常驻整图级内存，峰值主体就是应用分配的输出缓冲；这与《大图加载内存优化方案》里“WIC 内部仍可能分配较大临时缓冲”的保守估计相比，实测更乐观（P1 映射模式下预算估算偏保守是安全的）。

\* 04 的 alloc_ms 取串行复测值；其余为批量日志。

串行复测对照：01 fullconv copy 4408.1 ms / 峰值 1794.3 MB；04 fullconv copy 2174.5 ms / 峰值 169.1 MB，与上表一致。

---

## 5. JPEG：`IWICBitmapSourceTransform` 缩放 + 区域拷贝

### 5.1 四块 512×512 瓦片（BGRA，分散到四角）

buf_mb 均为 1.00；`delta_peak_commit` 与 `delta_peak_ws` 全程仅 **1.1–1.7 MB**（就是瓦片输出缓冲 + 约 0.1–0.7 MB 内部开销）。

| ID | 档位 | closest_full（实际返回） | 顶排 rep0 / rep1 (ms) | 底排 rep2 / rep3 (ms) | 4 块合计 (ms) | 峰值增量 (MB) |
|---|---|---|---:|---:|---:|---:|
| 01 | 1/8 | 2500×2934 | 361.0 / 345.3 | 1948.5 / 2242.5 | 4897.4 | 1.1 |
| 01 | 1/4 | 5000×5867 | 307.6 / 307.1 | 2119.7 / 2336.9 | 5071.3 | 1.1 |
| 01 | 1/2 | 10000×11733 | 243.0 / 239.4 | 2155.6 / 2450.6 | 5088.5 | 1.2 |
| 01 | 1/1 | 20000×23466 | 170.4 / 174.2 | 2102.6 / 2154.6 | 4601.8 | 1.7 |
| 02 | 1/8 | 1488×744 | 138.1 / 143.8 | 197.4 / 216.3 | 695.6 | 1.1 |
| 02 | 1/4 | 2976×1488 | 95.9 / 87.0 | 155.2 / 212.1 | 550.2 | 1.1 |
| 02 | 1/2 | 5952×2976 | 49.3 / 49.4 | 173.8 / 219.8 | 492.3 | 1.2 |
| 02 | 1/1 | 11904×5952 | 61.1 / 77.3 | 365.3 / 377.7 | 881.4 | 1.5 |
| 03 | 1/8 | 1488×744 | 181.3 / 182.4 | 263.8 / 231.4 | 858.9 | 1.1 |
| 03 | 1/4 | 2976×1488 | 93.7 / 100.9 | 160.9 / 240.1 | 595.6 | 1.1 |
| 03 | 1/2 | 5952×2976 | 51.9 / 53.4 | 177.2 / 215.0 | 497.5 | 1.2 |
| 03 | 1/1 | 11904×5952 | 39.6 / 40.0 | 246.9 / 266.7 | 593.1 | 1.5 |

规律：

- **耗时由纵向位置主导**：顶部两角快、底部两角慢，同排左右差异很小；说明解码是按行从顶部顺序推进的。
- 同一张图 4 块瓦片合计时间与整图完整解码（01: 4.4–4.6 s；02/03: 0.47–0.87 s）处于同一量级甚至更长；**每次调用都不复用上次解码结果**。
- 01 的 1/2、1/1 顶排反而比 1/8 快（243/170 ms vs 361 ms），1/8 并没有比 1/4、1/2 更快，说明单块延迟更多取决于“重扫文件头 + 解码到目标行”的固定流程，而不是缩放档位。

串行复测：01 1/8 四瓦片顶排 339.6 / 358.2 ms，底排 1851.8 / 2150.0 ms，合计 4699.6 ms、峰值 1.1 MB。

### 5.2 整张 1/8 缩放图一次拷贝

| ID | 请求 | closest_full | 实际 rect | copy_ms | buf_mb | delta_peak_commit_mb | 结果 |
|---|---|---|---:|---:|---:|---|
| 01 | 2500×2933 | 2500×2934 | 2500×2934 | 2305.3 | 27.98 | 28.1 | OK，fnv 有值 |
| 02 | 1488×744 | 1488×744 | 1488×744 | 240.2 | 4.22 | 4.3 | OK |
| 03 | 1488×744 | 1488×744 | 1488×744 | 197.1 | 4.22 | 4.3 | OK |

对比整图 fullconv：01 从 1790 MB / 4.4–4.6 s 降到 28 MB / 2.3 s；02/03 从 270 MB / 0.47–0.87 s 降到 4.3 MB / 0.20–0.24 s。**1/8 整张缩放是 JPEG 最划算的代理图路径**。

### 5.3 JPEG 像素一致性校验（verify）

`02 JPEG`，请求 1/8（closest 1488×744），取区域 `(100,100, 512×512)`：

- region 拷贝 155.5 ms，整张 1/8 拷贝 188.6 ms（full_buf 4.22 MB，峰值增量 4.3 MB）
- `fnv_crop_from_full = aaae952b9313cb37`，`fnv_region = aaae952b9313cb37`
- `bytes_equal = true`，`mismatched_rows = 0`

说明缩放后的坐标语义（先缩放后裁剪）和区域像素内容都正确。

---

## 6. PNG：区域拷贝（原生尺寸，无缩放）与 FormatConverter / Scaler

### 6.1 `convrect`（FormatConverter 直接矩形输出 BGRA，512×512）

| ID | 左上 copy_ms | 右下 copy_ms | 右下/左上 | buf_mb | delta_peak_commit_mb | delta_peak_ws_mb |
|---|---:|---:|---:|---:|---:|---:|
| 04 | 208.9 | 2342.6 | 11.2× | 1.00 | 1.1 | 1.3 |
| 05 | 185.6 | 1592.9 | 8.6× | 1.00 | 1.1 | 1.2 |
| 06 | 140.8 | 2011.5 | 14.3× | 1.00 | 1.1 | 1.2 |

### 6.2 `xform` 原生尺寸（BGR24）四块 512×512 瓦片

closest_full 均等于原图；`closest_fmt=BGR24`、`same=true`；buf 0.75 MB；`ok=true`；峰值增量 **0.8 MB**（commit）/ 1.0 MB（WS）。

| ID | 顶排 rep0 / rep1 (ms) | 底排 rep2 / rep3 (ms) | 4 块合计 (ms) | fullconv 整图 copy_ms |
|---|---:|---:|---:|---:|
| 04 | 195.9 / 197.1 | 2010.3 / 2208.7 | 4612.0 | 2273.3 |
| 05 | 180.8 / 179.4 | 1480.1 / 1624.1 | 3464.4 | 1653.0 |
| 06 | 136.3 / 129.5 | 1739.1 / 2009.0 | 4013.8 | 1946.3 |

- 底排单块耗时已接近整图解码一次；4 块合计约为整图解码的 2 倍。耗时只随 y 变化、与 x 基本无关。
- 请求 512×512 缩放（`reqFull=512,512`）时：`closest_full` 仍是 7680×5760 / 6720×4416 / 4992×7680，实际只取左上原始 512×512 区域，**没有缩放发生**。
- 请求 BGRA 直接拷贝：三张图都失败，`status=ERR 参数错误。 (0x80070057)`，耗时 0.0 ms，进程无崩溃；只能先拿 BGR24 再由上层转 BGRA。

### 6.3 PNG 像素一致性校验（verify）

`06 PNG` 原生尺寸，取区域 `(1000,2000, 512×512)`（BGR24）：

- 整张拷贝 1900.5 ms / 109.69 MB / 峰值增量 110.0 MB；region 拷贝 614.3 ms
- `fnv_crop_from_full = e54259fa31ee442d`，`fnv_region = e54259fa31ee442d`
- `bytes_equal = true`，`mismatched_rows = 0`

### 6.4 `scaler`（BitmapScaler Fant + Converter 缩放到 1/8）

| ID | dst 尺寸 | buf_mb | copy_ms | total_ms | delta_peak_commit_mb | delta_peak_ws_mb |
|---|---|---:|---:|---:|---:|---:|
| 04 PNG | 960×720 | 2.64 | 2305.7 | 2327.3 | 2.7 | 3.0 |
| 05 PNG | 840×552 | 1.77 | 2566.7 | 2607.5 | 1.8 | 2.1 |
| 06 PNG | 624×960 | 2.29 | 2050.4 | 2071.6 | 2.4 | 2.6 |
| 01 JPEG（补测） | 2500×2933 | 27.97 | 2341.2 | 2370.5 | 28.1 | 28.2 |

- PNG 走 BitmapScaler 可以**流式缩放**，峰值仅 1.8–3.0 MB（而不是整图 113–169 MB），但耗时与整图解码基本一致（2.0–2.6 s），没有加速。
- JPEG 01 同样支持流式缩放，峰值 ≈ 输出缓冲 28 MB；耗时 2.34 s 与 xform 1/8 的 2.31 s 相当。

---

## 7. 综合判断与 P2 建议

### 7.1 核心判断

1. **内存维度：WIC 确实可以做到不分配整图缓冲。** 无论是 JPEG 的 `IWICBitmapSourceTransform`（缩放+区域，1 MB/块）、PNG 的原生矩形流式解码（0.8–1.3 MB/块），还是 `BitmapScaler` 缩放（1.8–28 MB），峰值都只与输出尺寸相关，与源图像素量无关。
2. **CPU/延迟维度：WIC 不是随机访问解码器。** 每次 `CopyPixels` 都从图像顶部重新流式解压，没有跨调用缓存；目标区域越靠下越慢，底排瓦片耗时接近整图解码（01 JPEG 约 1.9–2.5 s/块，04 PNG 约 2.0–2.2 s/块）。瓦片工作线程按视口任意位置取块时，延迟完全不可控（缩放到大图下半屏会卡数秒），比现在“整图一次解码 + 内存裁剪瓦片”更慢。
3. **格式/尺寸限制多：**
   - JPEG：仅 1/1、1/2、1/4、1/8 四档缩放，尺寸还会按 MCU 对齐取整（必须使用 `GetClosestSize` 返回值作为 `CopyPixels` 的 `uiWidth/uiHeight`）；无旋转/翻转支持（EXIF 方向仍需应用侧处理）。
   - PNG：无任何缩放；只支持 BGR24 输出，直接要 BGRA 失败（`0x80070057`），需应用侧逐行扩成 BGRA（额外 CPU 与代码复杂度）。
   - 两种格式 `DoesSupportTransform` 都只有 `Rotate0=true`。
4. **对 P1 的好消息：** 实测 WIC JPEG/PNG 的 `CopyPixels` 是流式输出，内部额外内存仅 0.3–4.0 MB，远小于整图缓冲；P1 映射模式“WIC 内部可能分配较大临时缓冲”的保守预算（需要的 1/2 等系数）可视为安全余量，无需因此缩小可用阈值。

### 7.2 P2 采用方案（建议）

**不建议做 `PixelSource::Region`（让瓦片线程直接向 WIC 请求区域）**：虽然能省内存，但随机取块延迟是“整图扫描”级别，交互不可用，且 PNG 还不支持缩放和 BGRA 直出。

建议按以下两层落地 P2：

1. **首屏代理图（低内存快速可见）**
   - JPEG：用 `IWICBitmapSourceTransform` 的 1/8 档（或按 `GetClosestSize` 选择合适档位）整张拷贝，直接输出 BGRA → 上传到 GPU 作为首屏/适配视图代理图；再按需切到全分辨率映射图。
     - 实测：01 469 MP → 2500×2934、28 MB、约 2.3 s（整图解码需 1.8 GB / 4.4 s）；02/03 70 MP → 1488×744、4.3 MB、约 0.2 s（整图 270 MB / 0.5–0.9 s）。
     - 注意用 `GetClosestSize` 返回的实际尺寸（如 2500×2934），不要硬算 W/8，且尺寸取整按返回值为准。
   - PNG：用 `IWICBitmapScaler`（Fant）+ `IWICFormatConverter` 直接输出 BGRA8 缩放到 1/8 或适配视图尺寸（或其 2 的幂档位）；峰值内存 1.8–3.0 MB，耗时约等于一次整图解码（2.0–2.6 s）。也可先用 `xform` BGR24 取全图 1/8 后应用侧转 BGRA，内存同样很低，但需自行处理 BGR24→BGRA 转换。
   - 应用行为：有代理图即可先完成“打开可见 + 缩放平移预览”；大图（尤其 01）首屏不再等待整图解码，也不必先分配 1.8 GB。
2. **真正的全分辨率瓦片来源：沿用 P0/P1 + 持久化瓦片金字塔缓存**
   - 打开时后台按 P1 流程整图流式解码写入临时映射文件（WIC 内部额外内存仅数 MB），瓦片线程继续从映射区裁剪/盒式下采样生成 512×512 瓦片（现有 TileWorker 逻辑不变）。
   - 为了做到“第二次打开秒开”和彻底避免 1.8 GB 临时文件重复解码，P2 可选做**持久化瓦片金字塔/代理图磁盘缓存**（按 文件路径 + 大小 + mtime 做 key，缓存 1/8、1/4、1/2 及全分辨率瓦片），之后打开直接读缓存。
   - 只有在“必须无缓存、跨格式、任意缩放/区域即时解码”需求明确时，才评估引入 libvips 等支持真随机区域解码的专用库（需权衡依赖体积与打包）；在当前需求下 WIC 代理图 + 现有映射/瓦片架构足够。

### 7.3 如果仍想利用 WIC 区域接口的边界用法

- 可用于**非交互的批处理/导出场景**（如生成低分辨率预览、缩略图、单次局部快照），每次请求只吃小缓冲，内存可控。
- 不用于交互式瓦片流水线；也不建议把 WIC 解码器实例缓存到瓦片线程——实测每次调用耗时仍与位置相关，缓存 WIC 对象不会消除重复扫描（本报告未验证对象复用是否改善，需另行实测；从行为看每次 `CopyPixels` 都重新开始扫描）。

---

## 8. 风险与注意事项

1. **JPEG 缩放档位离散**：只有 1/1、1/2、1/4、1/8；若需要其他缩放级别（如 1/3、1/6），要在最近档位输出上再做应用侧下采样，或仅用于代理图。
2. **尺寸对齐**：`GetClosestSize` 会按 MCU/偶数取整（01 的 1/8 返回 2500×2934 而非 2500×2933）；调用 `CopyPixels` 必须传入返回值作为 `uiWidth/uiHeight`，矩形坐标基于缩放后尺寸空间。
3. **PNG 限制**：不支持缩放；只允许 BGR24；直接 BGRA 会 `E_INVALIDARG`；走 BGR24 需应用侧行转换（并注意 4 字节对齐/stride）。
4. **旋转/翻转**：WIC 变换接口对测试 JPEG/PNG 都不支持旋转/翻转（仅 Rotate0），EXIF Orientation 仍按现有 `apply_orientation_bgra` 处理。
5. **计时波动**：同机测量受 CPU/磁盘缓存影响，绝对毫秒数有 ±10–30% 波动，但“顶部快、底部接近整图、内存仅瓦片级”的相对规律在 6 张图与串行复测中一致。
6. **进程峰值口径**：报告中的内存为进程级 `PeakPagefileUsage/PeakWorkingSetSize` 增量，包含调用方输出缓冲；若用 `--mem` 在完整应用内采样，还需叠加应用自身基线与纹理池占用，重点看 `PrivateMemorySize64` 与提交量。

---

## 9. 附：关键原始日志索引

| 内容 | 路径 |
|---|---|
| JPEG 汇总 | `_deltest\wic_probe\results\jpeg\_summary.md` |
| PNG 汇总 | `_deltest\wic_probe\results\png\summary.md` |
| 01 fullconv | `_deltest\wic_probe\results\jpeg\01_fullconv.txt` |
| 01 xform 1/8 四瓦片 | `_deltest\wic_probe\results\jpeg\01_xform_s8_4tiles.txt` |
| 01 xform 1/8 整张 | `_deltest\wic_probe\results\jpeg\01_xform_s8_full.txt` |
| 04 fullconv | `_deltest\wic_probe\results\png\04_fullconv.txt` |
| 04 xform 四瓦片 | `_deltest\wic_probe\results\png\04_xform_s1_bgr24_4tiles.txt` |
| 04 scaler 1/8 | `_deltest\wic_probe\results\png\04_scaler_8.txt` |
| 04 BGRA 请求失败 | `_deltest\wic_probe\results\png\04_xform_s1_bgra_fail.txt` |
| 探针源码 | `_deltest\wic_probe\src\main.rs` |
| 探针构建 | `_deltest\wic_probe\Cargo.toml`（`cargo build --release --offline`） |

（注：`_deltest` 位于 `.gitignore`，属于本地临时验证目录；报告正文在 `docs\WIC-P2-验证报告.md`。）
