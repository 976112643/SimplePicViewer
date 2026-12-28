param(
    [string]$Exe = 'E:\0Projects\rust_projects\picviewer\_target\release\SimplePicViewer.exe',
    [string]$Img = '',
    [int]$DebounceMs = -1,
    [string]$Label = 'run',
    [int]$Iters = 120,
    [int]$StepMs = 20,
    [int]$Settle = 2200,
    [int]$TailMs = 2200,
    [string]$Shot = ''
)

# 窗口缩放帧间隔实测：真实拖动窗口尺寸（SetWindowPos 振荡），读程序 PICVIEWER_FRAME_LOG=1 的 FRAMES 行。
# -Img '' 为空态；-DebounceMs 0 = 关闭缩放节流（对照旧行为），-1 = 用程序默认值。

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public class RB {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
'@
[void][RB]::SetProcessDPIAware()

$log = Join-Path $env:TEMP 'simplepicviewer.log'

Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | ForEach-Object { $_.CloseMainWindow() | Out-Null }
Start-Sleep -Milliseconds 400
Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 300
if (Test-Path $log) { Remove-Item $log -Force -ErrorAction SilentlyContinue }

$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = $Exe
$psi.Arguments = if ($Img) { '"' + (Resolve-Path $Img).Path + '"' } else { '' }
$psi.UseShellExecute = $false
$psi.EnvironmentVariables['PICVIEWER_FRAME_LOG'] = '1'
if ($DebounceMs -ge 0) { $psi.EnvironmentVariables['PICVIEWER_RESIZE_DEBOUNCE_MS'] = "$DebounceMs" }
$proc = [System.Diagnostics.Process]::Start($psi)

# 等主窗口完全起来（eframe 初始化 + 首帧渲染）后再取句柄，避免拿到启动早期的过渡窗口
Start-Sleep -Milliseconds 2800
$h = [IntPtr]::Zero
for ($i = 0; $i -lt 40; $i++) {
    $proc.Refresh()
    if ($proc.HasExited) { throw "进程提前退出 exit=$($proc.ExitCode)" }
    $c = [IntPtr]$proc.MainWindowHandle
    if ($c -ne [IntPtr]::Zero) {
        $rr = New-Object RB+RECT
        [void][RB]::GetWindowRect($c, [ref]$rr)
        $ww = $rr.R - $rr.L; $wh = $rr.B - $rr.T
        if ($ww -ge 800 -and $wh -ge 600) { $h = $c; break }
    }
    Start-Sleep -Milliseconds 250
}
if ($h -eq [IntPtr]::Zero) { throw '窗口没起来' }
Start-Sleep -Milliseconds 500
$okMove = [RB]::SetWindowPos($h, [IntPtr]::Zero, 20, 130, 1400, 900, 0x0004)
if (-not $okMove) { throw "SetWindowPos 失败 h=$h" }
Start-Sleep -Milliseconds $Settle

$proc.Refresh(); $cpu0 = $proc.TotalProcessorTime.TotalMilliseconds
$sw = [System.Diagnostics.Stopwatch]::StartNew()
for ($i = 0; $i -lt $Iters; $i++) {
    $t = $i / [double]($Iters - 1)
    $tri = 1.0 - [Math]::Abs(2.0 * $t - 1.0)   # 0 → 1 → 0
    $w = [int](1180 + 300 * $tri)
    $hh = [int](770 + 170 * $tri)
    [void][RB]::SetWindowPos($h, [IntPtr]::Zero, 20, 130, $w, $hh, 0x0004)
    Start-Sleep -Milliseconds $StepMs
}
$dragMs = $sw.ElapsedMilliseconds
$proc.Refresh(); $cpuUsed = [int]($proc.TotalProcessorTime.TotalMilliseconds - $cpu0)
Start-Sleep -Milliseconds $TailMs
if ($Shot) {
    Add-Type -AssemblyName System.Drawing
    $rr = New-Object RB+RECT
    [void][RB]::GetWindowRect($h, [ref]$rr)
    $bw = $rr.R - $rr.L; $bh = $rr.B - $rr.T
    $bmp = New-Object System.Drawing.Bitmap($bw, $bh)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($rr.L, $rr.T, 0, 0, (New-Object System.Drawing.Size($bw, $bh)))
    $g.Dispose(); $bmp.Save($Shot, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
    "SHOT $Shot ${bw}x${bh}"
}
Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | Stop-Process -Force

"=== $Label  drag=${dragMs}ms  cpu=${cpuUsed}ms  debounce=$DebounceMs  img=$Img ==="
if (Test-Path $log) { Select-String -Path $log -Pattern '^FRAMES ' | ForEach-Object { $_.Line } } else { '(no log)' }
if (Test-Path $log) { Remove-Item $log -Force -ErrorAction SilentlyContinue }