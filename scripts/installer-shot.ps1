# CI (Windows): a real picture of the NSIS installer's first page, the
# welcome page with the sidebar bitmap (src-tauri/installer/nsis-sidebar.bmp,
# 164 x 314 at 1x), so the art can be checked against the separator above
# the buttons (desktop review r1 S17). Starts the installer as a learner
# would (no /S), waits for its window, saves the window and the whole screen
# to installer-shot/, then closes the installer without installing.
# Prints SHOT lines; exits 1 when no window came.
param([Parameter(Mandatory = $true)] [string] $Setup)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class ShotWin {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
}
'@
[void][ShotWin]::SetProcessDPIAware()

$out = Join-Path (Get-Location) 'installer-shot'
New-Item -ItemType Directory -Force -Path $out | Out-Null

function Save-Screen([int] $x, [int] $y, [int] $w, [int] $h, [string] $name) {
  $bmp = New-Object System.Drawing.Bitmap $w, $h
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($x, $y, 0, 0, $bmp.Size)
  $bmp.Save((Join-Path $out "$name.png"), [System.Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose(); $bmp.Dispose()
  Write-Host "SHOT saved $name.png ($w x $h)"
}

$p = Start-Process -FilePath $Setup -PassThru
$hwnd = [IntPtr]::Zero
foreach ($i in 1..120) {
  Start-Sleep -Milliseconds 500
  $p.Refresh()
  if ($p.HasExited) { break }
  if ($p.MainWindowHandle -ne [IntPtr]::Zero -and [ShotWin]::IsWindowVisible($p.MainWindowHandle)) {
    $hwnd = $p.MainWindowHandle
    break
  }
}
if ($hwnd -eq [IntPtr]::Zero) {
  Write-Host 'SHOT FAIL the installer showed no window within 60 s'
  if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
  exit 1
}
Write-Host "SHOT window '$($p.MainWindowTitle)'"
[void][ShotWin]::SetForegroundWindow($hwnd)
# Its page draws after the window shows; the screen's DPI is printed for the 1x check.
Start-Sleep -Seconds 3
$r = New-Object ShotWin+RECT
[void][ShotWin]::GetWindowRect($hwnd, [ref] $r)
$g = [System.Drawing.Graphics]::FromHwnd([IntPtr]::Zero)
Write-Host "SHOT screen dpi $($g.DpiX); window $($r.Left),$($r.Top) to $($r.Right),$($r.Bottom)"
$g.Dispose()
Save-Screen $r.Left $r.Top ($r.Right - $r.Left) ($r.Bottom - $r.Top) 'nsis-first-page'
$s = [System.Windows.Forms.SystemInformation]::VirtualScreen
Save-Screen $s.Left $s.Top $s.Width $s.Height 'nsis-first-page-screen'
Stop-Process -Id $p.Id -Force
Start-Sleep -Seconds 1
