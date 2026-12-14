$null=New-Item -ItemType Directory -Force -Path (Join-Path $PSScriptRoot 'review')
$ErrorActionPreference='Stop'
$path=Join-Path $env:LOCALAPPDATA 'OrbitBar\status.json'
function Get-BarHealth { Get-Content -LiteralPath $path -Raw | ConvertFrom-Json }
$before=Get-BarHealth
if ($before.full -or $before.start -or $before.panel -ne 'None' -or !$before.top -or $before.keyboard) { throw 'Desktop busy' }
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class OrbitScreenFixture {
 [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
 [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h,int command);
 [DllImport("user32.dll")] public static extern bool DestroyWindow(IntPtr h);
 [DllImport("user32.dll")] public static extern int GetSystemMetrics(int index);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr CreateWindowEx(uint ex,string cls,string name,uint style,int x,int y,int w,int h,IntPtr parent,IntPtr menu,IntPtr instance,IntPtr param);
 [DllImport("user32.dll")] public static extern bool SetLayeredWindowAttributes(IntPtr h,uint color,byte alpha,uint flags);
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
 public static IntPtr Make() {
    var hwnd=CreateWindowEx(0x80028,"Static","OrbitBar fullscreen regression",0x80000000,0,0,GetSystemMetrics(0),GetSystemMetrics(1),IntPtr.Zero,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero);
    if(hwnd==IntPtr.Zero || !SetLayeredWindowAttributes(hwnd,0,1,2)) throw new Exception("Window creation failed");
    ShowWindow(hwnd,8);
    return hwnd;
 }
}
"@
$ctx=[OrbitScreenFixture]::SetThreadDpiAwarenessContext([IntPtr](-4))
$fg=[OrbitScreenFixture]::GetForegroundWindow()
$hwnd=[OrbitScreenFixture]::Make()
try {
    for($n=0;$n -lt 30;$n++){
        Start-Sleep -Milliseconds 100
        $active=Get-BarHealth
        if($active.full -and !$active.top -and !$active.dock){break}
    }
} finally {
    $null=[OrbitScreenFixture]::DestroyWindow($hwnd)
    $null=[OrbitScreenFixture]::SetThreadDpiAwarenessContext($ctx)
}
for($n=0;$n -lt 30;$n++){
    Start-Sleep -Milliseconds 100
    $after=Get-BarHealth
    if(!$after.full -and $after.top -and $after.at -gt $active.at){break}
}
$result=[ordered]@{fixture='Win32 transparent borderless full monitor';topBefore=$before.top;fullDetected=$active.full;topHidden=!$active.top;dockHidden=!$active.dock;topRestored=($after.top -and !$after.full);appbarRestored=($after.workTop -eq $before.topHeight);sameForeground=([OrbitScreenFixture]::GetForegroundWindow() -eq $fg);sameProcess=$after.pid -eq $before.pid}
$result|ConvertTo-Json|Tee-Object -FilePath (Join-Path $PSScriptRoot 'review\fullscreen.json')
if (!$result.topRestored -or !$result.fullDetected -or !$result.topHidden -or !$result.dockHidden -or !$result.appbarRestored) {throw 'Fullscreen regression'}
