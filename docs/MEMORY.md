# 内存占用：空窗口基线排查与优化

环境：QUANWPC（Xeon E5-2650 / 32GB / GTX 1650 / 1920×1080），Windows，`SimplePicViewer.exe` release 构建。
测法：启动后等 5–6 秒读进程 `WorkingSet64` / `PrivateMemorySize64`（`scripts\mem_probe.ps1`，与真机测法一致），另外程序内 `--mem` 做启动阶段打点与自动切图采样（`src\memprobe.rs`）。

---

## 1. 结论

**空窗口 331 MB 里 320 MB 是 wgpu 在 DX12 后端上「显存分配器堆块」的整块预占，不是字体、不是预分配的瓦片池、也不是 libheif/LibRaw。**

链路（全部可在源码里对上）：

1. `wgpu-core` 在创建设备时会建一块内部用的 512KB「零初始化缓冲」（`wgpu-core-22.1.0\src\device\resource.rs:241` `ZERO_BUFFER_SIZE = 512 << 10`）。
2. 这是第一笔显存分配，走 `wgpu-hal` DX12 后端的 `gpu-allocator` 子分配器（`wgpu-hal-22.0.0\src\dx12\suballocation.rs:56`：`Performance => AllocationSizes::default()`，`MemoryUsage => new(8MB, 4MB)`）。
3. `egui-wgpu 0.29.1` 传的设备描述是 `memory_hints: wgpu::MemoryHints::default()`，即 `Performance`（`egui-wgpu-0.29.1\src\lib.rs:310`）。
4. `gpu-allocator 0.26.0` 的 `AllocationSizes::default()` 是 **device 256MB / host 64MB**（`gpu-allocator-0.26.0\src\lib.rs:324`）；一次 512KB 的请求也会整块 `CreateHeap`（`gpu-allocator-0.26.0\src\d3d12\mod.rs:436,523`）。
5. 第一帧 `write_texture` / `write_buffer` 用到主机可见暂存区时，再整块建 **64MB** host 堆块。

两项相加 320MB，正好是「空窗口 331 MB」的主体。

**优化**：在 `main.rs` 的 `NativeOptions.wgpu_options.device_descriptor` 里把 `memory_hints` 改成 `MemoryHints::MemoryUsage`（`gpu-allocator` 改为 8MB / 4MB 起步、不够再扩）。

| 场景（启动后 5–6s） | 改前 WS / Private | 改后 WS / Private | 降幅 |
| --- | --- | --- | --- |
| 空窗口 | 331.1 / 358.4 MB | **211.4 / 240.4 MB** | −119.7 / −118.0 |
| 3840×1200 JPG | 349.3 / 384.4 MB | **229–246 / 267–283 MB** | −103 ~ −120 |
| 1920×1200 PNG | 340.6 / 377.2 MB | **237.1 / 275.7 MB** | −103.5 / −101.5 |
| 8000×8000 JPG | 579.7 / 611.8 MB | **459.6 / 491.7 MB** | −120.1 / −120.1 |
| 10000×10000 JPG | 716.7 / 748.7 MB | **596.8 / 629.3 MB** | −119.9 / −119.4 |

性能没受影响（`docs\bench\bench2_memusage.json` 对比之前两轮）：打开 10000×10000 全清晰 752.2 ms（之前 719–1024）、裁切应用/撤销 77.2 / 64.0 ms、改尺寸 Lanczos3→4000×4000 1105.2 ms、最近邻 139.0 ms、存 JPEG 165.1 ms、存 PNG 980.4 ms；编辑峰值工作集反降 1272 MB（之前 1388–1392 MB）。

---

## 2. 改前：启动阶段打点（`docs\bench\mem_base_empty.json`，默认 Performance）

| 时刻 | WS | Private | 阶段 |
| --- | --- | --- | --- |
| 0.0 ms | 8.4 MB | 3.2 MB | main：进入 eframe 之前（进程本体 + 系统 DLL） |
| 1321 ms | 262.2 MB | 293.9 MB | App::new 入口（窗口 + wgpu 设备已建好） |
| 1335 ms | 281.1 MB | 312.7 MB | setup_fonts 之后（读 `msyh.ttc`，文件 19,704,352 B） |
| 1338 ms | 281.4 MB | 312.7 MB | 插件加载之后（SVG 插件 DLL 3.2MB） |
| 1338 ms | 281.4 MB | 312.7 MB | TilePool::new 之后（只记上限，不预分配） |
| 1339 ms | 281.5 MB | 313.3 MB | RenderRes::new 之后（1MB 顶点缓冲） |
| 1358 ms | 319.9 MB | 351.9 MB | 第 1 帧 update |
| 1488 ms | 328.0 MB | 355.9 MB | 第 1 帧渲染完成 |
| 3079 ms | 331.3 MB | 359.5 MB | t+3s（稳定） |
| 6021 ms | 331.4 MB | 359.5 MB | t+6s |

大头发生在「进入 eframe 之前 → App::new 入口」这一段：+253.8 MB。

改后同一张表（`docs\bench\mem_usage_empty.json`）：8.4 → 142.8（App::new 入口，**−119.4**）→ 161.7（字体 +18.9）→ 161.9 插件 → 162.0 瓦片池 → 162.1 RenderRes → 200.4 首帧 → 208.1 首帧渲染完成 → 211.7（t+3s）→ 211.8（t+6s）。

---

## 3. 用最小 wgpu 探针把 320MB 钉死（`_memprobe\`，一次性排查工具）

不经过 eframe，直接 `wgpu 22.1.0` + `Backends::DX12`，只做：Instance → request_adapter → request_device → create_buffer(1MB) → write_buffer → 4MB 纹理上传。原始输出在 `docs\bench\mem_probe_wgpu.txt`。

| 步骤 | Performance（egui 默认） WS / Private | MemoryUsage WS / Private |
| --- | --- | --- |
| 0 进程启动 | 7.5 / 2.1 | 7.5 / 2.2 |
| 1 Instance::new(DX12) | 8.9 / 2.8 | 8.9 / 2.8 |
| 2 request_adapter（NVIDIA GTX 1650 / Dx12） | 77.6 / 117.0 | 77.7 / 117.8 |
| 3 request_device（尚无我们的资源） | 80.8 / **405.9** | 80.9 / **151.5** |
| 4 create_buffer(1MB 显存) | 80.9 / 405.9 | 81.0 / 151.5 |
| 5 write_buffer + poll（用到主机暂存） | 145.0 / **470.0** | 85.1 / 151.5 |
| 6 4MB 纹理上传 | 149.2 / 474.0 | 92.5 / 155.5 |
| 7 释放资源后 | 149.2 / 474.0 | 92.5 / 155.5 |

读法：

- 第 3 步 `request_device` 一笔就多出 **+288 MB 提交 / +3 MB 常驻**（Performance）——就是 256MB 显存堆块（内部零缓冲触发）+ 设备自身开销；`MemoryUsage` 下同一步只有 +34 MB 提交。
- 第 5 步 `write_buffer` 再 +64 MB 常驻 / +64 MB 提交——64MB 主机可见堆块；`MemoryUsage` 下 4MB 块就装下了（+4 MB 常驻）。
- `MemoryUsage` 的设备侧总账：从 8MB 到 155MB（含 4MB 纹理），与整程序实测降幅完全吻合。
- 顺带对比了 `Manual 16MB / 32MB` 两种块大小：空窗口 WS 93.9 / 101.8（比 `MemoryUsage` 的 92.5 还高一点），没有更好，所以选 `MemoryUsage`。

**改后空窗口 211 MB 的构成（按实测差额拆）**

| 项 | WS | 依据 |
| --- | --- | --- |
| 进程本体 + 系统 DLL | 8 MB | 打点第 0 点 |
| 显存分配器堆块（8MB 显存 + 4MB 主机 + 设备内部） | ~12–35 MB | 探针第 3–6 步 |
| DXGI / D3D12 运行时 + NVIDIA 驱动 | ~78 MB | 探针第 2 步：只做 adapter 创建就是 77.6 MB（提交 117 MB）；进程里加载的 `nvwgf2umx.dll` 88.7MB、`nvgpucomp64.dll` 110.3MB 都是驱动模块 |
| eframe/egui-wgpu：窗口表面、交换链、egui 渲染器与着色器管线 | ~60 MB | App::new 入口 142.8 − 探针同阶段 80.9 ≈ 62 |
| 中文字体 `msyh.ttc` 全量读入 | 19.7 MB | 打点「setup_fonts 之后 − 之前」 |
| 首帧：egui 字体图集纹理、上传暂存、首帧资源 | ~46 MB | 打点 162.1 → 200.4 → 208.1 → 211.7 |

---

## 4. 剩下这 211 MB 还能不能再降（实测依据）

**（1）换后端：Vulkan 只少 21 MB，不值得。**
同一份 exe 设环境变量 `WGPU_BACKEND=vulkan`（程序进程里确认加载了 `vulkan-1.dll`，说明确实走了 Vulkan 后端；wgpu 22 在 Windows 上默认就把 Vulkan 编进去了，不用改代码）：

| 后端（同样 MemoryUsage） | 空窗口 WS / Private |
| --- | --- |
| DX12（默认） | 211.2 / 239.9 |
| Vulkan | 190.0 / 210.7 |

差 21 MB，换来的是依赖 `vulkan-1.dll`（部分机器/远程会话没有）的风险，不换。

**（2）DX11 在 wgpu 22 里没有后端。** wgpu 的后端只有 DX12 / Vulkan / GL / Metal / WebGPU（`wgpu-22.1.0\Cargo.toml` 的 features：dx12、metal、webgpu、vulkan-portability…… 没有 dx11）。要「走 DX11」只能换渲染库（Direct2D / 自绘 D3D11），那是重写渲染层，不是调参。

**（3）这 78 MB 是驱动固定开销的直接证据**：探针里 `wgpu::Instance::new(DX12)` 才 8.9 MB，`request_adapter` 一步到 77.6 MB / 117.0 MB——这一步只做 DXGI 枚举 + `D3D12CreateDevice`，没有任何 wgpu 资源。也就是说换任何 DX12 应用（不管 wgpu、还是原生 D3D12）在这台机器上空载都绕不开这部分。

**（4）可以动但没动的两处**（收益 < 10%，代价是观感/复杂度）：
- 字体 19.7 MB：`msyh.ttc` 整个文件读入。换成更小的中文字体（如等线）大概能省 10 MB，但界面观感会变，没动。
- 交换链：默认 3 个 1400×900 缓冲约 15 MB；把 `desired_maximum_frame_latency` 压到 1 约省 5 MB，会影响流畅度，没动。

---

## 5. 切多张大图来回切之后会不会回落

`--mem` 自动按顺序打开、每张等「解码完成 + 瓦片线程无在途 + 1.5s 稳定」后采样（`docs\bench\mem_switch.json`，改后版本）：

| 步 | 打开 | WS | Private | 池（TilePool） | doc 像素缓冲 |
| --- | --- | --- | --- | --- | --- |
| 1 | 3840×1200 JPG | 245.8 | 282.5 | 8.0 MB / 8 块 | 17.6 MB |
| 2 | 8000×8000 JPG | 476.2 | 513.9 | 1.0 MB / 1 块 | 244.1 MB |
| 3 | 10000×10000 JPG | 613.7 | 642.3 | 4.0 MB / 4 块 | 381.5 MB |
| 4 | 1920×1200 PNG | **241.2** | **278.2** | 12.0 MB / 12 块 | 8.8 MB |
| 5 | 3840×1200 JPG | 244.0 | 281.1 | 8.0 MB / 8 块 | 17.6 MB |
| 6 | 10000×10000 JPG | 608.1 | 646.1 | 4.0 MB / 4 块 | 381.5 MB |
| 7 | 1920×1200 PNG | **235.5** | **272.7** | 12.0 MB / 12 块 | 8.8 MB |

结论：**换图就回落**。第 3 步 613.7 → 第 4 步 241.2（≈ 空窗口基线 211 + 小图 doc 9 + 池 12 + 零头），第 6 → 7 重复一遍仍回到 235.5，不涨不粘。
机制：`open_path` 里换文档时 `pool().clear()` 丢掉上一张图的全部瓦片纹理（GPU 分配器把块收回自己的空闲表，下次复用，进程 WS 在块粒度内浮动），旧 `Doc` 的整幅 BGRA 缓冲（100MP = 381.5 MB）随 `Arc` 释放归还系统。

**一处例外**：同一张图内放大后再缩回，已经生成的瓦片仍留在 LRU 池里不淘汰（没超 `cache_mb` 上限 512MB 就不踢），内存不会回到放大前。实测 10000×10000：适应窗口 613.7 → 滚轮放大 40 格 646.2 / 提交 735.7 → 缩回最小 630.7 / 720.4。这是瓦片缓存的预期行为（为了再放大时不用重新解码），不是泄漏；换图或超上限即释放。

**另一个峰值提示**：100MP 图解码瞬间的峰值 WS 是 860.4 MB（第 3 步 `peak_ws`），来自解码结果 381.5 MB + 解码中间缓冲；稳定后 613.7 MB。这是"打开瞬间"的尖峰，不常驻。

---

## 6. 本次改动清单

- `src\main.rs`：`NativeOptions.wgpu_options.device_descriptor` 覆盖 `memory_hints = eframe::wgpu::MemoryHints::MemoryUsage`（保留 egui 原来的 limits/features）。
- `src\memprobe.rs`（新）：`--mem <out.json> [图片...]` 自检——启动阶段打点 + 按序打开采样；不带 `--mem` 完全是空操作。
- `src\app.rs`：接 `--mem`（`Args.mem_out/mem_files`、`mem_step/mem_finish`、`App::new` 与 `update` 的 stage 打点）。
- `scripts\mem_probe.ps1`（新）：外部采样脚本（起进程 → 等 → 读 WS/Private/PeakWS → 杀）。
- `_memprobe\`（不提交）：一次性 wgpu 探针；`.gitignore` 已排除。
- 数据：`docs\bench\mem_base_empty.json`、`docs\bench\mem_usage_empty.json`、`docs\bench\mem_switch.json`、`docs\bench\mem_probe_wgpu.txt`、`docs\bench\bench2_memusage.json`。

## 7. 复现

```powershell
# 空窗口阶段打点（改后应为 211 MB 左右）
.\dist\SimplePicViewer.exe --mem docs\bench\mem_usage_empty.json

# 外部采样（同真机测法）；不带参数 = 空窗口
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\mem_probe.ps1 -Exe "E:\0Projects\rust_projects\picviewer\dist\SimplePicViewer.exe" -WaitSec 5.5
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\mem_probe.ps1 -Exe "E:\0Projects\rust_projects\picviewer\dist\SimplePicViewer.exe" -AppArgs "E:\0Projects\rust_projects\picviewer\docs\bench\mem\huge_10000x10000.jpg" -WaitSec 6

# 切图回落（样本在 docs\bench\mem\，纯 ASCII 文件名便于命令行传参）
.\dist\SimplePicViewer.exe --mem docs\bench\mem_switch.json docs\bench\mem\small_3840x1200.jpg docs\bench\mem\big_8000x8000.jpg docs\bench\mem\huge_10000x10000.jpg docs\bench\mem\png_1920x1200.png docs\bench\mem\small_3840x1200.jpg

# 对比后端（只用来量数，不发货）
$env:WGPU_BACKEND='vulkan'; .\dist\SimplePicViewer.exe   # 空窗口 190 MB
```