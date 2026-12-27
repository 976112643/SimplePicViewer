# build.ps1 — 定位 iscc.exe 并编译 SimplePicViewer.iss，出包到 installer\out\。
#
# 行为约定：
#   - 本机已有 Inno Setup（iscc.exe 在 PATH 或常见安装目录）：直接编译出包；
#   - 找不到 iscc：打印明确提示并以退出码 2 退出；
#   - 本脚本【不会】自动下载或安装 Inno Setup，也不调用 winget。
#
# 用法：
#   powershell -NoProfile -ExecutionPolicy Bypass -File installer\build.ps1

$ErrorActionPreference = 'Stop'

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Definition
$issPath   = Join-Path $scriptDir 'SimplePicViewer.iss'
$outDir    = Join-Path $scriptDir 'out'

# 1) 先在 PATH 上找
$iscc = $null
$cmd = Get-Command iscc.exe -ErrorAction SilentlyContinue
if ($cmd) { $iscc = $cmd.Source }

# 2) 常见安装目录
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

if (-not (Test-Path -LiteralPath $outDir)) {
    New-Item -ItemType Directory -Path $outDir | Out-Null
}

Write-Host "使用编译器：$iscc"
Write-Host "脚本：$issPath"
& $iscc /Q "$issPath"
$code = $LASTEXITCODE
if ($code -ne 0) {
    Write-Host "iscc 编译失败，退出码 $code"
    exit $code
}

Write-Host "出包完成：$outDir"
exit 0
