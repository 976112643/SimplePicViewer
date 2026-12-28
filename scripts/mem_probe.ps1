param(
  [string]$Exe = 'E:\0Projects\rust_projects\picviewer\dist\SimplePicViewer.exe',
  [string[]]$AppArgs = @(),
  [double]$WaitSec = 5.5,
  [switch]$KeepOpen
)
# 采样进程内存：WorkingSet64 / PrivateMemorySize64（与用户真机测法一致）
$ErrorActionPreference = 'Stop'
Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | ForEach-Object { try { $_.Kill() } catch {} }
Start-Sleep -Milliseconds 500
$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = $Exe
$psi.WorkingDirectory = Split-Path $Exe -Parent
if ($AppArgs.Count -gt 0) { $psi.Arguments = ($AppArgs -join ' ') }
$psi.UseShellExecute = $false
$p = [System.Diagnostics.Process]::Start($psi)
Start-Sleep -Milliseconds ([int]($WaitSec * 1000))
if ($p.HasExited) { "EXITED code=" + $p.ExitCode; exit 1 }
$p.Refresh()
$ws = $p.WorkingSet64 / 1MB
$priv = $p.PrivateMemorySize64 / 1MB
$peak = $p.PeakWorkingSet64 / 1MB
"pid={0}  ws={1:N1}MB  private={2:N1}MB  peakws={3:N1}MB  threads={4}" -f $p.Id, $ws, $priv, $peak, $p.Threads.Count
if (-not $KeepOpen) { try { $p.Kill() } catch {} }