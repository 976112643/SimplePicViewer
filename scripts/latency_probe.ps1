param(
    [string]$Exe = 'E:\0Projects\rust_projects\picviewer\_target\release\SimplePicViewer.exe',
    [string]$Mode = 'auto',
    [string]$Img = '',
    [string]$Out = '',
    [int]$DurMs = 3000,
    [int]$DragMs = 2000,
    [int]$IntervalMs = 4,
    [string]$WndLog = ''
)
# 低延迟呈现实验：以固定 4ms 间隔连续移动鼠标 / 拖动标题栏，应用侧写帧率与鼠标消息排队延迟日志。
# 阶段：idle 1s（CPU 基线）→ steady（画布高频鼠标移动）→ idle 1s → drag（标题栏原生拖动）→ idle 1s
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Threading;
public static class LatP {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, UIntPtr e);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int cx, int cy, uint f);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("winmm.dll")] public static extern uint timeBeginPeriod(uint p);
    [DllImport("winmm.dll")] public static extern uint timeEndPeriod(uint p);
    public static void Steady(int x, int y, int durMs, int intervalMs) {
        for (int i = 0; i < durMs / Math.Max(1, intervalMs); i++) {
            SetCursorPos(x + (i % 2 == 0 ? 6 : -6), y + (i % 4 < 2 ? 4 : -4));
            Thread.Sleep(intervalMs);
        }
    }
    public static int Drag(IntPtr h, int sx, int sy, int durMs, int intervalMs) {
        SetCursorPos(sx, sy); Thread.Sleep(80);
        RECT r0; GetWindowRect(h, out r0);
        mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero); Thread.Sleep(60);
        int n = durMs / Math.Max(1, intervalMs);
        int half = n / 2;
        int peak = 0;
        for (int i = 0; i < n; i++) {
            int dx = (i < half) ? 1 : -1;
            mouse_event(0x0001, dx, 0, 0, UIntPtr.Zero);
            if ((i % 4) == 0 || i == half - 1) {
                RECT r; GetWindowRect(h, out r);
                int d = Math.Abs(r.L - r0.L);
                if (d > peak) peak = d;
            }
            Thread.Sleep(intervalMs);
        }
        mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero);
        return peak;
    }
    public static ulong NowMs() { return (ulong)(DateTimeOffset.UtcNow.ToUnixTimeMilliseconds()); }
}
'@
[void][LatP]::SetProcessDPIAware()
if (-not $Out) { $Out = Join-Path $PSScriptRoot "..\_target\lat_$Mode.log" }
$marksPath = "$Out.marks"
Remove-Item $marksPath -ErrorAction SilentlyContinue
Get-Process SimplePicViewer -ErrorAction SilentlyContinue | ForEach-Object { try { $_.Kill() } catch {} }
Start-Sleep -Milliseconds 300
$env:PICVIEWER_PRESENT = $Mode
$env:PICVIEWER_LATENCY_LOG = $Out
if ($WndLog) {
    Remove-Item $WndLog -ErrorAction SilentlyContinue
    $env:PICVIEWER_WND_LOG = $WndLog
} else {
    Remove-Item Env:PICVIEWER_WND_LOG -ErrorAction SilentlyContinue
}
if ($Img -and $Img.Length -gt 0) {
    $p = Start-Process -FilePath $Exe -ArgumentList @($Img) -PassThru
} else {
    $p = Start-Process -FilePath $Exe -PassThru
}
Start-Sleep -Milliseconds 350
$h = [IntPtr]::Zero
$deadline = (Get-Date).AddSeconds(15)
while ((Get-Date) -lt $deadline) {
    $p.Refresh()
    if ($p.HasExited) { throw "进程提前退出，exit=$($p.ExitCode)" }
    $cand = [IntPtr]$p.MainWindowHandle
    if ($cand -ne [IntPtr]::Zero) {
        $t = New-Object LatP+RECT
        if ([LatP]::GetWindowRect($cand, [ref]$t)) {
            if (($t.R - $t.L) -gt 600 -and ($t.B - $t.T) -gt 400) { $h = $cand; break }
        }
    }
    Start-Sleep -Milliseconds 200
}
if ($h -eq [IntPtr]::Zero) { throw "window not ready" }
[LatP]::SetWindowPos($h, [IntPtr]::Zero, 20, 130, 1400, 900, 0x0004) | Out-Null
[LatP]::SetForegroundWindow($h) | Out-Null
Start-Sleep -Milliseconds 2200
$rStart = New-Object LatP+RECT
[LatP]::GetWindowRect($h, [ref]$rStart) | Out-Null
Write-Output ("START win=({0},{1})-({2},{3})" -f $rStart.L, $rStart.T, $rStart.R, $rStart.B)
function Mark([string]$name) { Add-Content -Path $marksPath -Value ("{0} {1}" -f [LatP]::NowMs(), $name) }
[LatP]::timeBeginPeriod(1) | Out-Null
try {
    # 阶段 1：idle 1s（CPU 基线）
    Mark 'idle1_start'; $p.Refresh(); $c0 = $p.TotalProcessorTime
    Start-Sleep -Milliseconds 1000
    $p.Refresh(); $idle1 = ($p.TotalProcessorTime - $c0).TotalMilliseconds
    Mark 'idle1_end'
    # 阶段 2：steady 高频鼠标移动（画布中心附近）
    Mark 'steady_start'; $p.Refresh(); $c0 = $p.TotalProcessorTime
    [LatP]::Steady(720, 480, $DurMs, $IntervalMs)
    $p.Refresh(); $steady = ($p.TotalProcessorTime - $c0).TotalMilliseconds
    Mark 'steady_end'
    # 阶段 3：idle 1s
    Start-Sleep -Milliseconds 1000
    # 阶段 4：原生标题栏拖动（窗口 (20,130)，标题栏客户区 y=16）
    Mark 'drag_start'; [LatP]::SetForegroundWindow($h) | Out-Null; Start-Sleep -Milliseconds 80; $p.Refresh(); $c0 = $p.TotalProcessorTime
    $moved = [LatP]::Drag($h, 540, 146, $DragMs, $IntervalMs)
    $p.Refresh(); $drag = ($p.TotalProcessorTime - $c0).TotalMilliseconds
    Mark 'drag_end'
    # 阶段 5：idle 1s
    Mark 'idle2_start'; $p.Refresh(); $c0 = $p.TotalProcessorTime
    Start-Sleep -Milliseconds 1000
    $p.Refresh(); $idle2 = ($p.TotalProcessorTime - $c0).TotalMilliseconds
    Mark 'idle2_end'
    $r = New-Object LatP+RECT
    [LatP]::GetWindowRect($h, [ref]$r) | Out-Null
    Write-Output ("MODE={0} steady_ms={1} drag_ms={2} interval={3}ms drag_peak_dx={4} win=({5},{6})-({7},{8}) cpu_ms: idle1={9:F0} steady={10:F0} drag={11:F0} idle2={12:F0}" -f $Mode, $DurMs, $DragMs, $IntervalMs, $moved, $r.L, $r.T, $r.R, $r.B, $idle1, $steady, $drag, $idle2)
    Start-Sleep -Milliseconds 700
} finally {
    [LatP]::timeEndPeriod(1) | Out-Null
    if (-not $p.HasExited) { try { $p.Kill() } catch {} }
    Remove-Item Env:PICVIEWER_PRESENT -ErrorAction SilentlyContinue
    Remove-Item Env:PICVIEWER_LATENCY_LOG -ErrorAction SilentlyContinue
    Remove-Item Env:PICVIEWER_WND_LOG -ErrorAction SilentlyContinue
}