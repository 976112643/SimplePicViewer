# build.ps1 — 一键出包：检查环境 → 递增版本号 → 重新编译主程序 → 编译 Inno 安装包 → 同步到 dist\。
#
# 默认行为：
#   1) 确认 Inno Setup（iscc.exe）与安装脚本可用；
#   2) 调用 scripts\version.ps1 -Bump：按「日期 + 当日版数」自动递增根目录 VERSION，
#      并同步 Cargo.toml、SimplePicViewer.iss、README、打包说明与 dist\使用说明.txt；
#   3) cargo build --release --target-dir _target（确保主程序内嵌本次版本号）；
#   4) 编译 scripts\SimplePicViewer.iss，产物落到 scripts\out\；
#   5) 将主程序与安装包同步到 dist\。
#
# 参数：
#   -NoBump         不递增版本号，沿用当前 VERSION（用于同版本重打安装包）
#   -SkipCargoBuild 跳过 cargo build（仅在确认 _target\release\SimplePicViewer.exe 已是最新版本时使用）
#
# 找不到 Inno Setup 时：打印明确提示并以退出码 2 退出；不会自动下载或安装 Inno Setup。
#
# 用法：
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build.ps1

param(
    [switch]$NoBump,
    [switch]$SkipCargoBuild
)

$ErrorActionPreference = 'Stop'

$scriptDir   = Split-Path -Parent $MyInvocation.MyCommand.Definition
$projectRoot = Split-Path -Parent $scriptDir
$issPath     = Join-Path $scriptDir 'SimplePicViewer.iss'
$outDir      = Join-Path $scriptDir 'out'
$versionPs1  = Join-Path $scriptDir 'version.ps1'
$exePath     = Join-Path $projectRoot '_target\release\SimplePicViewer.exe'
$distDir     = Join-Path $projectRoot 'dist'

# 1) 先确认 Inno Setup 与安装脚本可用，环境不满足时不递增版本号
$iscc = $null
$cmd = Get-Command iscc.exe -ErrorAction SilentlyContinue
if ($cmd) { $iscc = $cmd.Source }

if (-not $iscc) {
    $candidates = @(
        "${env:ProgramFiles}\Inno Setup 6\iscc.exe",
        "${env:ProgramFiles(x86)}\Inno Setup 6\iscc.exe",
        "${env:ProgramFiles}\Inno Setup 5\iscc.exe",
        "${env:ProgramFiles(x86)}\Inno Setup 5\iscc.exe"
    )
    foreach ($c in $candidates) {
        if ($c -and (Test-Path -LiteralPath $c)) { $iscc = $c; break }
    }
}

if (-not $iscc) {
    Write-Host '未安装 Inno Setup，需用户安装后重试'
    Write-Host '请先安装 Inno Setup 6（官网 https://jrsoftware.org/isdl.php），安装后重新运行本脚本。'
    exit 2
}

if (-not (Test-Path -LiteralPath $issPath)) {
    Write-Host "找不到安装脚本：$issPath"
    exit 1
}

# 2) 版本号：默认自动递增；-NoBump 只读取当前版本
if ($NoBump) {
    $version = & powershell -NoProfile -ExecutionPolicy Bypass -File $versionPs1 -Show
    if ($LASTEXITCODE -ne 0 -or -not $version) {
        Write-Host "读取版本号失败：$versionPs1"
        exit 1
    }
    $version = ($version | Select-Object -Last 1).Trim()
} else {
    $version = & powershell -NoProfile -ExecutionPolicy Bypass -File $versionPs1 -Bump
    if ($LASTEXITCODE -ne 0 -or -not $version) {
        Write-Host "版本号递增失败：$versionPs1"
        exit 1
    }
    $version = ($version | Select-Object -Last 1).Trim()
}
Write-Host "本次版本：$version"

# 3) 编译主程序（内嵌 VERSION）
if (-not $SkipCargoBuild) {
    Write-Host '编译主程序：cargo build --release --target-dir _target'
    Push-Location $projectRoot
    try {
        & cargo build --release --target-dir _target
        $cargoCode = $LASTEXITCODE
    } finally {
        Pop-Location
    }
    if ($cargoCode -ne 0) {
        Write-Host "cargo build 失败，退出码 $cargoCode"
        exit $cargoCode
    }
}

if (-not (Test-Path -LiteralPath $exePath)) {
    Write-Host "找不到主程序：$exePath（请先 cargo build --release --target-dir _target）"
    exit 1
}

if (-not (Test-Path -LiteralPath $outDir)) {
    New-Item -ItemType Directory -Path $outDir | Out-Null
}

Write-Host "使用编译器：$iscc"
Write-Host "脚本：$issPath"
# 清掉 scripts\out 里旧版本的安装包，避免同目录残留多个版本混淆
Get-ChildItem -LiteralPath $outDir -Filter 'SimplePicViewer-Setup-*.exe' -ErrorAction SilentlyContinue |
    Remove-Item -Force -ErrorAction SilentlyContinue
& $iscc /Q "$issPath"
$code = $LASTEXITCODE
if ($code -ne 0) {
    Write-Host "iscc 编译失败，退出码 $code"
    exit $code
}

$setupName = "SimplePicViewer-Setup-$version.exe"
$setupOut  = Join-Path $outDir $setupName
if (-not (Test-Path -LiteralPath $setupOut)) {
    Write-Host "编译结束但未找到安装包：$setupOut"
    exit 1
}

# 4) 同步到 dist\（同时清理 dist 里旧版本安装包）
if (-not (Test-Path -LiteralPath $distDir)) {
    New-Item -ItemType Directory -Path $distDir | Out-Null
}
Get-ChildItem -LiteralPath $distDir -Filter 'SimplePicViewer-Setup-*.exe' -ErrorAction SilentlyContinue |
    Remove-Item -Force -ErrorAction SilentlyContinue
Copy-Item -LiteralPath $exePath -Destination (Join-Path $distDir 'SimplePicViewer.exe') -Force
Copy-Item -LiteralPath $setupOut -Destination (Join-Path $distDir $setupName) -Force

Write-Host "出包完成：$outDir\$setupName"
Write-Host "已同步到 dist\：SimplePicViewer.exe、$setupName"
exit 0