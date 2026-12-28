# 简单图片查看器 安装器交付与验证记录

## 交付物

| 产物 | 路径 | 大小 | SHA-256 |
| --- | --- | --- | --- |
| 安装包 | `dist\SimplePicViewer-Setup-0.1.0.exe` | 7,260,569 B | `898F71F0AD8688E3F4C5435FD49360F9C308AF8C6016EA12633130D326670F88` |
| 主程序 | `dist\SimplePicViewer.exe` | 13,167,616 B | `823EAAED34B99837E04F161A5B126F3F74A0CECBBCA623E3C1C3F7016E3C6556` |

安装包公网链接见最终交付消息。安装包由 Inno Setup 6.7.4 编译（`scripts\build.ps1` → `scripts\out\`，已同步到 `dist\`）。

## 本次改动

- 安装向导「选择附加任务」新增默认勾选任务 `defaultapp`：**将简单图片查看器设为默认图片查看器（安装完成后打开系统默认应用设置）**。
- 勾选后完成页执行 `SimplePicViewer.exe --assoc-dialog`：登记全部 13 个图片格式、打开「设为默认图片查看器」引导卡片，并自动拉起 Windows「默认应用」设置页；同时勾选「启动简单图片查看器」时只启动这一个实例。
- 新增命令行：
  - `SimplePicViewer.exe --assoc-dialog`：登记全部格式 + 打开默认应用引导卡片 + 自动拉起系统设置页；
  - `SimplePicViewer.exe --set-default`：登记全部格式 + 直接拉起系统设置页（不开主窗口，退出码 0）。
- Windows 10/11 默认应用受 `UserChoice` 保护：安装器不写 `UserChoice`、不做哈希绕过；只登记 `SimplePicViewer.Image` ProgID、`Software\SimplePicViewer\Capabilities`、`RegisteredApplications`、右键菜单与 13 个扩展名的 `OpenWithProgids`，默认由用户在系统设置里确认。
- 安装脚本增加 `ChangesAssociations=yes`（安装/卸载通知 Shell 刷新「打开方式」列表与右键菜单）；卸载时清理 `Software\SimplePicViewer` 整键与随包目录。
- 程序设置页「文件关联」与首次启动引导卡片改为打开系统「默认应用」设置页（Windows 11 直接定位到本应用设置页 `ms-settings:defaultapps?registeredAppUser=SimplePicViewer`，Windows 10 打开通用默认应用页）。
- `dist\使用说明.txt`、`scripts\README-打包.md` 已同步安装后默认关联确认步骤。

## 本机（Windows 10 19045）系统行为实测

- `IApplicationAssociationRegistrationUI::LaunchAdvancedAssociationUI` 在本机只弹出系统提示「若要更改默认应用，请转到“设置”>“应用”>“默认应用”」，不能直接改默认。
- `SHOpenWithDialog`（含 `OAIF_ALLOW_REGISTRATION`）在本机只出现一次性打开程序选择框，不带「始终使用此应用」勾选框，不能用来设默认。
- 系统合法入口是「默认应用」设置页 →「按应用设置默认值」→ 简单图片查看器 →「管理」→ 逐个格式选择简单图片查看器。实测本机设置页已列出「简单图片查看器」及其 13 个格式（见截图）。

## 验证结果

### 1. 静默安装（自定义临时目录 `_target\installtest\app`，`/VERYSILENT /LOG`）

- 退出码 0。
- 文件落地：`SimplePicViewer.exe`、`使用说明.txt`、`icon.ico`、`plugins\svg_decoder\{plugin.toml,svg_decoder.dll}`、`unins000.exe/.dat`。
- 开始菜单：`%APPDATA%\Microsoft\Windows\Start Menu\Programs\简单图片查看器\简单图片查看器.lnk`、`卸载 简单图片查看器.lnk`，目标路径正确；桌面快捷方式（默认勾选 `desktopicon`）指向安装目录 exe。
- 卸载项：`HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{9C4E2A71-6F3B-4D82-A5C9-1E7B6D3F0824}_is1`，DisplayName「简单图片查看器 版本 0.1.0」、DisplayVersion 0.1.0、UninstallString 指向安装目录 `unins000.exe`。
- 注册表：
  - `HKCU\Software\Classes\SimplePicViewer.Image\shell\open\command` = `"<安装目录>\SimplePicViewer.exe" "%1"`；
  - `HKCU\Software\RegisteredApplications\SimplePicViewer` = `Software\SimplePicViewer\Capabilities`；
  - `Capabilities\ApplicationName` = `简单图片查看器`，`FileAssociations` 13 项（jpg/jpeg/png/gif/webp/bmp/tif/tiff/heic/heif/cr2/nef/arw）；
  - 右键项 `HKCU\Software\Classes\SystemFileAssociations\image\shell\SimplePicViewer` 默认「用简单图片查看器打开」，command 指向安装目录 exe；
  - 13 个扩展名 `OpenWithProgids` 均写入 `SimplePicViewer.Image`。
- Shell API `AssocQueryStringW(ProgID, ASSOCSTR_COMMAND)` 返回安装目录 `SimplePicViewer.exe`；`AssocQueryStringW(".jpg", ASSOCSTR_COMMAND)` 仍返回原默认 2345 看图王命令。
- 用户原有默认 `.jpg/.jpeg/.png/.gif/.webp/.bmp/.tif/.tiff/.heic`（2345Pic.*）与 `.heif`（照片 AppX）测试前后完全一致，未被修改。

### 2. 默认应用引导入口

- 启动安装后的 `SimplePicViewer.exe --assoc-dialog`：主窗口显示「设为默认图片查看器（可选）」引导卡片，并自动拉起 Windows「默认应用」设置页；点击卡片「打开系统『默认应用』设置」可再次拉起设置页。
- 启动 `SimplePicViewer.exe --set-default`：进程退出码 0，打开系统「默认应用」设置页，日志写入 `[assoc] mode=set-default ... register=OK uri=ms-settings:defaultapps`。
- 在系统设置「按应用设置默认值」中确认「简单图片查看器」已出现（带图标），点「管理」后显示 13 个格式及当前默认（测试时未点选任何格式，2345/照片默认保持不变）。

### 3. 静默卸载

- `unins000.exe /VERYSILENT` 退出码 0。
- 安装目录已删除；开始菜单目录与桌面快捷方式已删除；卸载项已删除。
- `HKCU\Software\SimplePicViewer`（含 `Capabilities`）、`HKCU\Software\Classes\SimplePicViewer.Image`、右键项 `SystemFileAssociations\image\shell\SimplePicViewer`、`RegisteredApplications\SimplePicViewer`、13 个扩展名 `OpenWithProgids\SimplePicViewer.Image` 全部清除。
- 用户默认关联仍保持测试前状态。

### 4. 交互安装器检查

- 启动安装包：先选「仅为安装（推荐）」→ 语言「简体中文」→ 选择目标位置（默认 `%LocalAppData%\Programs\SimplePicViewer`）→ 任务页三项默认全部勾选，其中默认打开方式下「将简单图片查看器设为默认图片查看器（安装完成后打开系统默认应用设置）」为默认勾选（见 `wizard_04_tasks.png`）。检查后取消退出，未写入系统。

### 5. 静态检查与单测

- `scripts\check_installer.ps1`：PASS 49，SKIP 0，FAIL 0。
- `cargo test --bin SimplePicViewer`：5 passed，0 failed。

## 截图

目录：`docs\shots\第八阶段安装器\`

- `wizard_04_tasks.png`：任务页默认勾选「设为默认图片查看器」
- `assoc_dialog_card.png`：`--assoc-dialog` 默认应用引导卡片
- `assoc_dialog_auto_settings.png`：安装后自动拉起系统「默认应用」设置页
- `assoc_dialog_button_opens_settings.png`：卡片按钮拉起系统设置页
- `set_default_headless_settings.png`：`--set-default` 打开系统设置页
- `settings_set_defaults_by_app.png` / `settings_by_app_chinese.png`：系统设置「按应用设置默认值」列表出现「简单图片查看器」
- `settings_app_manage_formats.png` / `settings_app_manage_formats_2.png`：简单图片查看器 13 个格式关联管理页（测试时保持原默认 2345/照片）

## 装完后双击图片的结论与操作

- **不会在未确认前自动改变现有默认**：Windows 10/11 保护 `UserChoice`，安装器与程序都不能静默替代用户选择；测试机默认仍是 2345 看图王。
- 安装向导默认勾选「将简单图片查看器设为默认图片查看器」，完成页点击结束后会打开本工具引导卡片并自动弹出系统「默认应用」设置页：
  1. Windows 10：设置 → 应用 → 默认应用 → 按应用设置默认值 → 简单图片查看器 → 管理 → 把 `.jpg` / `.jpeg` / `.png` / `.gif` / `.webp` / `.bmp` / `.tif` / `.tiff` / `.heic` / `.heif` 等设为「简单图片查看器」；
  2. Windows 11：直接进入「简单图片查看器」的默认应用页，逐项设为默认；
  3. 确认后双击这些图片即由 `SimplePicViewer.exe` 打开；未确认前仍由原默认程序打开。
- 已在系统设置里实际确认：本程序的 13 个格式均出现在「简单图片查看器 → 管理」列表中，系统已识别该应用；选为默认后系统会通过合法流程写入 `UserChoice`，双击即用本工具打开。