param([switch]$Snapshots,[switch]$All,[switch]$Pointer,[switch]$BarsOnly,[switch]$TopOnly,[switch]$NetworkOnly)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class OrbitClient {
 [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string title);
 [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr ctx);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Bounds b);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,uint msg,IntPtr w,IntPtr l);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint id);
 [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(long p);
 [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
 [DllImport("user32.dll")] public static extern bool GetCursorPos(out Point p);
 [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int key);
 [DllImport("user32.dll")] public static extern void mouse_event(uint flags,uint x,uint y,uint data,UIntPtr extra);
 public struct Point {public int X,Y;}
 [DllImport("user32.dll")] private static extern void keybd_event(byte code,byte scan,uint flags,UIntPtr extra);
 public static void DockShortcut(){
     foreach(int k in new int[]{0x10,0x11,0x12,0x5B,0x5C,0x44})if(GetAsyncKeyState(k)<0)throw new Exception("Keyboard busy");
     keybd_event(0x11,0,0,UIntPtr.Zero);
     keybd_event(0x12,0,0,UIntPtr.Zero);
     keybd_event(0x44,0,0,UIntPtr.Zero);
     keybd_event(0x44,0,2,UIntPtr.Zero);
     keybd_event(0x12,0,2,UIntPtr.Zero);
     keybd_event(0x11,0,2,UIntPtr.Zero);
 }
 public static Point Cursor() {Point p; GetCursorPos(out p);return p;}
 public static void Click(IntPtr h, int x, int y) {
    var b=Rect(h);
    if (!OwnPoint(h,b.X+x,b.Y+y)) throw new Exception("Not OrbitBar");
    if(GetAsyncKeyState(1)<0 || GetAsyncKeyState(2)<0)throw new Exception("Pointer in use");
    SetCursorPos(b.X+x,b.Y+y);
    System.Threading.Thread.Sleep(52);
    var p=Cursor();
    if (p.X!=b.X+x || p.Y!=b.Y+y || !OwnPoint(h,p.X,p.Y)) throw new Exception("Pointer moved");
    mouse_event(6,0,0,0,UIntPtr.Zero);
 }
 public struct Bounds {public int X,Y,R,B;}
 public static Bounds Rect(IntPtr h){Bounds b;GetWindowRect(h,out b);return b;}
 public static uint Owner(IntPtr h){uint pid; GetWindowThreadProcessId(h,out pid);return pid;}
 public static bool OwnPoint(IntPtr h,int x,int y){return WindowFromPoint(((long)y<<32)|(uint)x)==h;}
}
"@
$prev=[OrbitClient]::SetThreadDpiAwarenessContext([IntPtr](-4))
$state=Join-Path $env:LOCALAPPDATA 'OrbitBar\status.json'
function Get-BarState {Get-Content -LiteralPath $state -Raw|ConvertFrom-Json}
$top=[OrbitClient]::FindWindow('OrbitBar.Window.1','OrbitBar · 상단바')
$dock=[OrbitClient]::FindWindow('OrbitBar.Window.1','OrbitBar · Dock')
$panel=[OrbitClient]::FindWindow('OrbitBar.Window.1','OrbitBar · 패널')
$s=Get-BarState
foreach ($handle in @($top,$dock,$panel)){if (!$handle -or [OrbitClient]::Owner($handle) -ne $s.pid) {throw 'Window mismatch'}}
if ($s.full -or $s.panel -ne 'None' -or !$s.top -or $s.keyboard) {throw 'Desktop busy'}
$originalCursor=[OrbitClient]::Cursor()
$before=[OrbitClient]::GetForegroundWindow()
$rect=[OrbitClient]::Rect($top)
$scale=[OrbitClient]::GetDpiForWindow($top)/96.0
$width=($rect.R-$rect.X)/$scale
$review=Join-Path $PSScriptRoot 'review'
$null=New-Item -ItemType Directory -Force -Path $review
function Save-BarFrame([IntPtr]$h,[string]$name) {
    $b=[OrbitClient]::Rect($h)
    $w=$b.R-$b.X
    $height=$b.B-$b.Y
    if(!$Snapshots -or ![OrbitClient]::IsWindowVisible($h) -or ![OrbitClient]::OwnPoint($h, ($b.X+($w -shr 1)),($b.Y+($height -shr 1)))) {return}
    $img=[Drawing.Bitmap]::new($w,$height)
    $g=[Drawing.Graphics]::FromImage($img)
    try {
        $g.CopyFromScreen($b.X,$b.Y,0,0,$img.Size, [Drawing.CopyPixelOperation]::SourceCopy)
        $img.Save((Join-Path $review "$name.png"),[Drawing.Imaging.ImageFormat]::Png)
    } finally {$g.Dispose();$img.Dispose()}
}
function Send-BarClick([IntPtr]$h,[int]$x,[int]$y,[int]$btn=514){
    if ($Pointer -and $h -eq $top) {[OrbitClient]::Click($top,[int]($x*$scale),[int]($y*$scale)); return}
    $p=([int]($y*$scale) -shl 16) -bor ([int]($x*$scale))
    $null=[OrbitClient]::PostMessage($h,($btn-1),[IntPtr]1,[IntPtr]$p)
    $null=[OrbitClient]::PostMessage($h,$btn,[IntPtr]0,[IntPtr]$p)
}
function Close-BarPopup([IntPtr]$h){
    $null=[OrbitClient]::PostMessage($h,256,[IntPtr]27,[IntPtr]1)
    Start-Sleep -Milliseconds 135
}
$checks=@()
try {
    Save-BarFrame $top 'live-top'
    if($TopOnly) {return}
    if($NetworkOnly) {
        $right=if($width -ge 1560){243}else{182}
        $size=if($width -ge 1280){86}else{36}
        Send-BarClick $top ($width-$right-$size+16) 17
        Start-Sleep -Milliseconds 130
        $b=[OrbitClient]::Rect($panel)
        if(![OrbitClient]::IsWindowVisible($panel) -or [Math]::Abs(($b.R-$b.X)-540*$scale) -gt 1) {throw 'Network panel mismatch'}
        Save-BarFrame $panel 'live-network'
        Close-BarPopup $panel
        return
    }
    if($Pointer){
        $center=[int]($rect.R/2)
        $bottom=$s.screenBottom
        $null=[OrbitClient]::SetCursorPos($center,($bottom-8))
        Start-Sleep -Milliseconds 470
        $dr=[OrbitClient]::Rect($dock)
        Save-BarFrame $dock 'live-dock-normal'
        $checks+=[pscustomobject]@{name='Edge'; visible=[OrbitClient]::IsWindowVisible($dock); width=$dr.R-$dr.X; height=$dr.B-$dr.Y}
        if ($BarsOnly) {return}
        if ([OrbitClient]::IsWindowVisible($dock)) {
            $null=[OrbitClient]::SetCursorPos(($dr.X+[int](($scale*50)+($scale*58*7))),($dr.Y+[int]($scale*37)))
            Start-Sleep -Milliseconds 1750
            $v=Get-BarState
            $checks+=[pscustomobject]@{name='Preview'; visible=[OrbitClient]::IsWindowVisible($panel); thumbnails=$v.thumbnails}
            Close-BarPopup $panel
        }
        $null=[OrbitClient]::SetCursorPos($center,100)
        Start-Sleep -Milliseconds 930
    }
    $right=if($width -ge 1560){243}else{182}
    $network=if($width -ge 1280){86}else{36}
    $metrics=if($width -ge 930){196}else{65}
    $tests=[ordered]@{Metrics=$metrics;Audio=($width-$right-$network-20);System=23;Tray=($width-$right-$network-68)}
    if ($All) {
        $tests.Calendar=$width-65
        $tests.Network=$width-$right-$network+16
    }
    foreach($test in $tests.GetEnumerator()) {
        Send-BarClick $top $test.Value 13
        Start-Sleep -Milliseconds 125
        $b=[OrbitClient]::Rect($panel)
        $visible=[OrbitClient]::IsWindowVisible($panel)
        $focus=[OrbitClient]::GetForegroundWindow() -eq $panel
        if ($visible -and $test.Key -eq 'Metrics' -and [Math]::Abs(($b.R-$b.X)-$scale*610) -lt 2) {Save-BarFrame $panel 'live-metrics'}
        if ($visible -and $test.Key -eq 'Calendar' -and $focus -and $All) {Start-Sleep -Milliseconds 3300}
        elseif ($visible) {Start-Sleep -Milliseconds 220}
        $held=[OrbitClient]::IsWindowVisible($panel)
        $cal=if($test.Key -eq 'Calendar'){(Get-BarState).calendarConnected}
        Close-BarPopup $panel
        $checks+=[pscustomobject]@{name=$test.Key;visible=$visible;focus=$focus;held=$held;closed=![OrbitClient]::IsWindowVisible($panel);width=$b.R-$b.X;height=$b.B-$b.Y;calendarConnected=$cal}
    }
    if ($Pointer -and (Get-BarState).hotkey) { [OrbitClient]::DockShortcut() } else { $null=[OrbitClient]::PostMessage($top,786,[IntPtr]1,[IntPtr]0) }
    Start-Sleep -Milliseconds 175
    $visible=[OrbitClient]::IsWindowVisible($dock)
    $focus=[OrbitClient]::GetForegroundWindow() -eq $dock
    if ($visible) {Save-BarFrame $dock 'live-dock'}
    if ($visible) {
        Send-BarClick $dock 50 43 517
        Start-Sleep -Milliseconds 150
        $checks+=[pscustomobject]@{name='Dock menu';visible=[OrbitClient]::IsWindowVisible($panel);focus=[OrbitClient]::GetForegroundWindow() -eq $panel;width=([OrbitClient]::Rect($panel).R-[OrbitClient]::Rect($panel).X)}
    }
    Close-BarPopup $dock
    Start-Sleep -Milliseconds 860
    $checks+=[pscustomobject]@{name='Dock';visible=$visible;focus=$focus;closed=![OrbitClient]::IsWindowVisible($dock)}
} finally {
    if ([OrbitClient]::IsWindowVisible($panel)) {Close-BarPopup $panel}
    if ([OrbitClient]::GetForegroundWindow() -in @($panel,$dock,$top)) {$null=[OrbitClient]::SetForegroundWindow($before)}
    if ($Pointer){$null=[OrbitClient]::SetCursorPos($originalCursor.X,$originalCursor.Y)}
    $null=[OrbitClient]::SetThreadDpiAwarenessContext($prev)
}
$checks|ConvertTo-Json |Set-Content -LiteralPath (Join-Path $review 'windows.json') -Encoding utf8
$checks|Format-Table name,visible,focus,held,closed,width,height,calendarConnected,thumbnails
