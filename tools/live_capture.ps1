param(
    [string]$Exe = 'E:\0Projects\rust_projects\picviewer\_target\release\SimplePicViewer.exe',
    [string]$Img = '',
    [string]$Out = 'E:\0Projects\rust_projects\picviewer\docs\shots\第二阶段\shot.png',
    [int]$WheelUp = 0,
    [int]$WheelDown = 0,
    [string[]]$Keys = @(),
    [switch]$TabOnce,
    [int]$Settle = 900,
    [int]$X = 20,
    [int]$Y = 130,
    [int]$W = 0,
    [int]$H = 0
)

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public class W {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, int d, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
}
'@
[void][W]::SetProcessDPIAware()

$dir = Split-Path $Out -Parent
if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }

Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | ForEach-Object { $_.CloseMainWindow() | Out-Null }
Start-Sleep -Milliseconds 500
Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 400

if ($Img -and (Test-Path $Img)) {
    $full = (Resolve-Path $Img).Path
    $argList = @('"' + $full + '"')
    if ($TabOnce) { $argList += '--tab-once' }
    $proc = Start-Process -FilePath $Exe -ArgumentList $argList -PassThru
} else {
    $proc = Start-Process -FilePath $Exe -PassThru
}

# 等主窗口稳定（启动早期会有一个临时小窗，尺寸够大才算真窗口）
$h = [IntPtr]::Zero
for ($i = 0; $i -lt 60; $i++) {
    Start-Sleep -Milliseconds 250
    $proc.Refresh()
    if ($proc.HasExited) { throw "进程提前退出，exit=$($proc.ExitCode)" }
    $cand = [IntPtr]$proc.MainWindowHandle
    if ($cand -ne [IntPtr]::Zero) {
        $t = New-Object W+RECT
        if ([W]::GetWindowRect($cand, [ref]$t)) {
            if (($t.R - $t.L) -gt 600 -and ($t.B - $t.T) -gt 400) { $h = $cand; break }
        }
    }
}
if ($h -eq [IntPtr]::Zero) { throw '窗口没起来' }
Start-Sleep -Milliseconds 1500

# 只挪位置、不改尺寸（改尺寸会让 winit 在启动阶段重入而 panic）
$flags = [uint32](0x0001 -bor 0x0004)   # SWP_NOSIZE | SWP_NOZORDER
[void][W]::SetWindowPos($h, [IntPtr]::Zero, $X, $Y, $W, $H, $flags)
[void][W]::SetForegroundWindow($h)
Start-Sleep -Milliseconds 900

$r = New-Object W+RECT
[void][W]::GetWindowRect($h, [ref]$r)
$cx = $r.L + [int](($r.R - $r.L) / 2)
$cy = $r.T + [int](($r.B - $r.T) / 2)

if ($WheelUp -gt 0 -or $WheelDown -gt 0) {
    [void][W]::SetCursorPos($cx, $cy)
    Start-Sleep -Milliseconds 300
    for ($i = 0; $i -lt $WheelUp; $i++) {
        [W]::mouse_event(0x0800, 0, 0, 120, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 80
    }
    for ($i = 0; $i -lt $WheelDown; $i++) {
        [W]::mouse_event(0x0800, 0, 0, -120, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 80
    }
}

foreach ($k in $Keys) {
    [void][W]::SetForegroundWindow($h)
    Start-Sleep -Milliseconds 250
    [System.Windows.Forms.SendKeys]::SendWait($k)
    Start-Sleep -Milliseconds 700
}

Start-Sleep -Milliseconds $Settle
[void][W]::SetForegroundWindow($h)
Start-Sleep -Milliseconds 400

$proc.Refresh()
if ($proc.HasExited) { throw "进程已退出，exit=$($proc.ExitCode)" }
[void][W]::GetWindowRect($h, [ref]$r)
$cw = $r.R - $r.L
$ch = $r.B - $r.T
if ($cw -le 0 -or $ch -le 0) { throw "窗口矩形无效 ${cw}x${ch}" }

$bmp = New-Object System.Drawing.Bitmap($cw, $ch)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($r.L, $r.T, 0, 0, (New-Object System.Drawing.Size($cw, $ch)))
$g.Dispose()
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()

"SHOT $Out  window=${cw}x${ch} at ($($r.L),$($r.T))  pid=$($proc.Id)"
