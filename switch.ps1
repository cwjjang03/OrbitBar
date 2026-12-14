[CmdletBinding()]
param([switch]$Restore,[string]$Binary)
$ErrorActionPreference = 'Stop'
$old = 'Zebar Early Startup'
$new = 'OrbitBar Startup'
$legacy = Join-Path $env:LOCALAPPDATA 'Programs\Zebar'
$dir = Join-Path $env:LOCALAPPDATA 'Programs\OrbitBar'
$data = Join-Path $env:LOCALAPPDATA 'OrbitBar'
$exe = Join-Path $dir 'OrbitBar.exe'
$session = (Get-Process -Id $PID).SessionId
function Get-LocalBarProcess([string]$File) {
    Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($File)) -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -eq $session -and $_.Path -eq $File }
}
function Stop-OrbitBar {
    if (Get-LocalBarProcess $exe) {
        Start-Process -FilePath $exe -WindowStyle Hidden -ArgumentList '--quit' -Wait
        for ($i=0; $i -lt 50 -and (Get-LocalBarProcess $exe); $i++) {Start-Sleep -Milliseconds 160}
        if (Get-LocalBarProcess $exe) {throw 'OrbitBar did not exit cleanly'}
    }
}
function Restore-Zebar {
    if (Get-ScheduledTask -TaskName $new -ErrorAction SilentlyContinue) {
        Disable-ScheduledTask -TaskName $new | Out-Null
    }
    Stop-OrbitBar
    if (Test-Path -LiteralPath $exe) {Start-Process -FilePath $exe -WindowStyle Hidden -ArgumentList '--restore' -Wait}
    Enable-ScheduledTask -TaskName $old | Out-Null
    if (!(Get-LocalBarProcess "$legacy\zebar.exe")) {Start-ScheduledTask -TaskName $old}
    for ($i=0; $i -lt 60; $i++) {
        Start-Sleep -Milliseconds 250
        if ((Get-LocalBarProcess "$legacy\zebar.exe") -and (Get-LocalBarProcess "$legacy\ZebarDesktop.exe")) {return}
    }
    throw 'Check Zebar Early Startup'
}
$original=Get-ScheduledTask -TaskName $old
if ($original.Actions.Execute -ne "$legacy\ZebarDesktop.exe" -or $original.Actions.Arguments -ne 'startup') {throw 'Unexpected Zebar task'}
$existing=Get-ScheduledTask -TaskName $new -ErrorAction SilentlyContinue
if ($existing -and $existing.Actions.Execute -ne $exe) {throw 'Unexpected OrbitBar task'}
if ($Restore) {Restore-Zebar; return}
if (!$Binary) {
    if (!$env:CARGO_TARGET_DIR) {$env:CARGO_TARGET_DIR=Join-Path $env:LOCALAPPDATA 'OrbitBarBuild'}
    & cargo build --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml') --locked --release -j 8
    if ($LASTEXITCODE) {throw 'Build failed'}
    $Binary=Join-Path $env:CARGO_TARGET_DIR 'release\orbitbar.exe'
}
$Binary=(Resolve-Path -LiteralPath $Binary).Path
New-Item -ItemType Directory -Force -Path $dir,$data | Out-Null
$backup=Join-Path $data 'backup'
New-Item -ItemType Directory -Force -Path $backup | Out-Null
$xml=Export-ScheduledTask -TaskName $old
if (!(Test-Path -LiteralPath "$backup\Zebar.xml")) {$xml | Set-Content -LiteralPath "$backup\Zebar.xml" -Encoding Unicode}
$pre=Start-Process -FilePath $Binary -ArgumentList @('--probe',('"{0}\probe.json"' -f $data)) -WindowStyle Hidden -Wait -PassThru
if ($pre.ExitCode -ne 0) {throw 'Rust preflight failed'}
$probe=Get-Content -LiteralPath "$data\probe.json" -Raw | ConvertFrom-Json
if (!$probe.import.preferencesRead -or !$probe.audio -or !$probe.pins -or !$probe.probes) {throw 'Preflight data unavailable'}
if (!$existing) {
    $config=[xml]$xml
    $config.Task.Actions.Exec.Command=$exe
    $config.Task.Actions.Exec.WorkingDirectory=$dir
    $null=$config.Task.Actions.Exec.RemoveChild($config.Task.Actions.Exec.SelectSingleNode("*[local-name()='Arguments']"))
    if ($config.Task.Settings.Enabled) { $config.Task.Settings.Enabled='false' }
    $config.Task.RegistrationInfo.URI="\$new"
    Register-ScheduledTask -TaskName $new -Xml $config.OuterXml |Out-Null
}
try {
    Stop-OrbitBar
    if (Test-Path -LiteralPath $exe) {Copy-Item -LiteralPath $exe -Destination "$backup\OrbitBar-previous.exe" -Force}
    Copy-Item -LiteralPath $Binary -Destination $exe -Force
    if ((Get-FileHash -LiteralPath $Binary).Hash -ne (Get-FileHash -LiteralPath $exe).Hash) {throw 'File verification failed'}
    $z=Get-LocalBarProcess "$legacy\zebar.exe"
    if ($z) {$z|Stop-Process -Force}
    for ($i=0; $i -lt 60 -and (Get-LocalBarProcess "$legacy\ZebarDesktop.exe"); $i++) {Start-Sleep -Milliseconds 200}
    if (Get-LocalBarProcess "$legacy\ZebarDesktop.exe") {throw 'Zebar watcher still running'}
    $start=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    Enable-ScheduledTask -TaskName $new|Out-Null
    Start-ScheduledTask -TaskName $new
    $ready=$false
    for($i=0;$i -lt 80;$i++){
        Start-Sleep -Milliseconds 300
        $s=Get-Content -LiteralPath "$data\status.json" -Raw -ErrorAction SilentlyContinue | ConvertFrom-Json
        if ($s -and $s.at -gt $start -and $s.pid -in (Get-LocalBarProcess $exe).Id -and ($s.top -or $s.full) -and $s.hotkey -and $s.probes -and $s.pins -and $s.tray -and $s.audio -and $s.samples -and $s.workTop -eq $s.topHeight -and (!$s.taskbarHidden -or !$s.taskbarsVisible)) {
            $ready=$true
            break
        }
    }
    if (!$ready) {throw "OrbitBar health check failed. $($s|ConvertTo-Json -Compress)"}
    Disable-ScheduledTask -TaskName $old|Out-Null
    $s|ConvertTo-Json -Depth 4
} catch {
    $problem=$_
    Restore-Zebar
    throw $problem
}
