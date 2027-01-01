#requires -Version 7.0
# Run in the signed-in user's local console session, in a separate pwsh process.
param([switch]$CheckOnly, [string]$Reason = '')
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Get-FileRecord([string]$Path) {
    $file = Get-Item -LiteralPath $Path
    return @{
        name = $file.Name
        length = $file.Length
        sha256 = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    }
}

function Get-KitFiles {
    $files = @{}
    foreach ($name in 'measure.ps1','PowerProbe.cs','nunj.exe','paper.pdf') {
        $files[$name] = Get-FileRecord (Join-Path $PSScriptRoot $name)
    }
    return $files
}

function Read-PackageCounter {
    $rows = @(Get-CimInstance -ClassName Win32_PerfRawData_PowerMeterCounter_EnergyMeter -Filter "Name LIKE '%_PKG'")
    if ($rows.Count -ne 1 -or $rows[0].Name -cne $protocol.method.channel) {
        throw 'Expected exactly one matching CPU package counter'
    }
    return $rows[0]
}

function Get-CpuUsage($First, $Last) {
    $usage = [ordered]@{
        logical_processors = $null
        busy_100ns = $null
        total_100ns = $null
        one_cpu_percent = $null
    }
    $busy = $Last.Busy - $First.Busy
    $total = $Last.Total - $First.Total
    if ($First.Unavailable -or $Last.Unavailable) {
        $usage.unavailable = $First.Unavailable ?? $Last.Unavailable
    } elseif ($First.LogicalProcessors -ne $Last.LogicalProcessors) {
        $usage.unavailable = 'Logical processor count changed'
    } elseif ($total -le 0 -or $busy -lt 0 -or $busy -gt $total) {
        $usage.unavailable = 'Inconsistent CPU counters'
    } else {
        $usage.logical_processors = $First.LogicalProcessors
        $usage.busy_100ns = $busy
        $usage.total_100ns = $total
        # Total includes all logical processors. One fully busy logical processor is 100%.
        $usage.one_cpu_percent = 100.0 * $busy * $First.LogicalProcessors / $total
    }
    return $usage
}

function Show-Readiness($Conditions) {
    $first = [PowerProbe]::ReadCpu()
    Start-Sleep -Seconds 2
    $Conditions.system_cpu = Get-CpuUsage $first ([PowerProbe]::ReadCpu())
    $Conditions.last_input_ms = [PowerProbe]::LastInput()
    $now = [DateTimeOffset]::Now
    $uptime = [long][PowerProbe]::GetTickCount64()
    # GetLastInputInfo returns the low 32 bits of a session's last input tick.
    $idle = ($uptime - $Conditions.last_input_ms) -band 4294967295L
    $Conditions.uptime_seconds = [math]::Floor($uptime / 1000)
    $Conditions.input_idle_seconds = [math]::Floor($idle / 1000)
    $Conditions.last_input_estimate = $now.AddMilliseconds(-$idle).ToString('o')
    $Conditions | ConvertTo-Json -Depth 5
}

function Get-OtherProcesses($App) {
    foreach ($p in (Get-Process -Name nunj,Taskmgr,cargo,rustc -ErrorAction SilentlyContinue)) {
        if (!$App -or $p.Id -ne $App.Id) { $p.ProcessName }
    }
}

function Get-Conditions {
    $supply = [PowerProbe]::ReadSupply()
    $missing = @{}
    $brightness = $null
    try {
        $levels = @(Get-CimInstance -Namespace root/wmi -ClassName WmiMonitorBrightness)
        if ($levels.Count) { $brightness = @($levels | ForEach-Object { $_.CurrentBrightness }) }
    } catch { $missing.brightness = 'Brightness query unavailable' }
    if ($null -eq $brightness) { $missing.brightness = 'No brightness reading' }
    $network = $null
    try {
        $network = @([Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces() |
            Where-Object OperationalStatus -eq 'Up' |
            ForEach-Object { $_.NetworkInterfaceType.ToString() } | Sort-Object)
    } catch { $missing.network = 'Network status unavailable' }
    return @{
        scheme = [PowerProbe]::Scheme()
        overlay = [PowerProbe]::Overlay()
        ac_line = $supply.ac
        battery_present = ($supply.flags -band 128) -eq 0
        battery_saver = [bool]$supply.saver
        remote_session = ([PowerProbe]::GetSystemMetrics(0x1000) -ne 0 -or
            [PowerProbe]::WTSGetActiveConsoleSessionId() -ne [Diagnostics.Process]::GetCurrentProcess().SessionId)
        display_state = [PowerProbe]::Display
        display_changed = [PowerProbe]::DisplayChanged
        last_input_ms = [PowerProbe]::LastInput()
        busy = @(Get-OtherProcesses $null)
        resolution = @([PowerProbe]::GetSystemMetrics(0), [PowerProbe]::GetSystemMetrics(1))
        network = $network
        brightness = $brightness
        unavailable = $missing
    }
}

function Start-Reader([string]$Folder) {
    $info = [Diagnostics.ProcessStartInfo]::new((Join-Path $PSScriptRoot 'nunj.exe'))
    $info.UseShellExecute = $false
    $info.ArgumentList.Add((Join-Path $PSScriptRoot 'paper.pdf'))
    $info.Environment['LOCALAPPDATA'] = Join-Path $Folder 'local'
    $info.Environment['XDG_CONFIG_HOME'] = Join-Path $Folder 'config'
    return [Diagnostics.Process]::Start($info)
}

function Stop-Reader($App) {
    # Only close the exact process we launched. Never target an existing user process.
    if (!$App) { return }
    $stop = [ordered]@{
        after_segment = $measurement.segments.Count
        method = 'failed'
        exit_code = $null
    }
    $measurement.reader_stops += $stop
    if ($App.HasExited) {
        $stop.method = 'already_exited'
    } elseif ($App.CloseMainWindow() -and $App.WaitForExit(5000)) {
        $stop.method = 'closed'
    } elseif ($App.HasExited) {
        $stop.method = 'already_exited'
    } else {
        $App.Kill()
        $App.WaitForExit()
        $stop.method = 'killed'
    }
    $stop.exit_code = $App.ExitCode
}

function Save-Measurement {
    if ($measurement) {
        if (!(Test-Path -LiteralPath $raw)) { $null = New-Item -ItemType File -Path $raw }
        $measurement.files.raw = Get-FileRecord $raw
        $measurement.files.after = Get-KitFiles
        $measurement | ConvertTo-Json -Depth 10 |
            Set-Content -LiteralPath "$folder/measurement.json" -Encoding utf8NoBOM
        Write-Host "Measurement: $folder"
    }
}

function Assert-Interval([string]$State, $App) {
    if (@(Get-OtherProcesses $App).Count) { throw 'Another reader, build or Task Manager is running' }
    if ([PowerProbe]::LastInput() -ne $measurement.before.last_input_ms) { throw 'User input detected' }
    if ([PowerProbe]::Display -ne 1 -or [PowerProbe]::DisplayChanged) { throw 'Display state changed' }
    $supply = [PowerProbe]::ReadSupply()
    if ([PowerProbe]::Scheme() -ne $measurement.before.scheme -or
        [PowerProbe]::Overlay() -ne $measurement.before.overlay -or
        $supply.ac -ne $measurement.before.ac_line -or
        [bool]$supply.saver -ne $measurement.before.battery_saver) {
        throw 'Power settings changed'
    }
    if ($State -eq 'A') { return }
    $window = [PowerProbe]::Find($App.Id)
    if ($App.HasExited -or $window -eq [IntPtr]::Zero) { throw 'Missing paper.pdf window' }
    if ([PowerProbe]::IsIconic($window) -ne ($State -eq 'C')) { throw 'Wrong window state' }
}

$protocol = Get-Content -Raw -LiteralPath "$PSScriptRoot/protocol.json" -Encoding utf8 | ConvertFrom-Json
$initial = Get-KitFiles
foreach ($name in $initial.Keys) {
    if ($initial[$name].sha256 -ne $protocol.files.$name.sha256) { throw "Kit file changed: $name" }
}
if ($protocol.schema -ne 1 -or $protocol.method.order -cne 'ABCABCA' -or
    $protocol.method.settle_ms -ne 30000 -or $protocol.method.measure_ms -ne 180000) {
    throw 'Wrong measurement protocol'
}
Add-Type -Path "$PSScriptRoot/PowerProbe.cs"
$reader = $null
$awake = $false
$measurement = $null
$raw = $null
try {
    [PowerProbe]::Subscribe()
    $before = Get-Conditions
    if ($CheckOnly) { Show-Readiness $before }
    $null = Read-PackageCounter
    if ($before.remote_session) { throw 'Run in the active local console session' }
    if ($before.display_state -ne 1) { throw 'Turn on the display before measuring' }
    if ($before.busy.Count) { throw ("Already running: " + ($before.busy -join ', ')) }
    if ($CheckOnly) {
        return
    }
    $previous = @(Get-ChildItem -LiteralPath $PSScriptRoot -Directory -Filter 'attempt-*' |
        Sort-Object Name | ForEach-Object { (Get-FileRecord (Join-Path $_.FullName 'measurement.json')).sha256 })
    if ($previous.Count -and [string]::IsNullOrWhiteSpace($Reason)) { throw 'Supply -Reason for a new attempt' }
    $index = $previous.Count + 1
    $folder = Join-Path $PSScriptRoot ('attempt-{0:D6}' -f $index)
    $null = New-Item -ItemType Directory -Path $folder
    $raw = Join-Path $folder 'raw.csv'
    $measurement = @{
        schema = 1
        attempt = @{ number = $index; previous = $previous; reason = $Reason }
        candidate = $protocol.candidate
        files = @{ before = $initial; after = $null; raw = $null }
        method = $protocol.method
        before = $before
        after = $null
        segments = @()
        reader_stops = @()
        exit_code = 1
    }
    $awake = [PowerProbe]::SetThreadExecutionState(2147483651u) -ne 0
    if (!$awake) { throw 'Cannot keep the display awake' }
    Write-Host 'Measuring idle power. Leave the PC untouched for about 25 minutes.'
    foreach ($state in 'A','B','C','A','B','C','A') {
        if ($state -eq 'A') {
            Stop-Reader $reader
            $reader = $null
        } elseif ($state -eq 'B') {
            $reader = Start-Reader $folder
            for ($i = 0; $i -lt 300; $i++) {
                if ($reader.HasExited) { throw 'Nunjari exited before opening the document' }
                $window = [PowerProbe]::Find($reader.Id)
                if ($window -ne [IntPtr]::Zero) { break }
                Start-Sleep -Milliseconds 100
            }
            if ($window -eq [IntPtr]::Zero) { throw 'Timed out opening paper.pdf' }
            Start-Sleep -Seconds 10
        } else {
            if (![PowerProbe]::ShowWindowAsync($window, 6)) { throw 'Cannot minimize the window' }
        }
        Start-Sleep -Milliseconds 30000
        Assert-Interval $state $reader
        if ($reader) { $cpu0 = $reader.TotalProcessorTime.Ticks }
        $start = [DateTimeOffset]::Now.ToString('o')
        $a = Read-PackageCounter
        $system0 = [PowerProbe]::ReadCpu()
        Start-Sleep -Milliseconds 180000
        $b = Read-PackageCounter
        $system1 = [PowerProbe]::ReadCpu()
        $end = [DateTimeOffset]::Now.ToString('o')
        Assert-Interval $state $reader
        if ($b.Energy -le $a.Energy -or $b.Time -le $a.Time) { throw 'Counter did not advance' }
        $segment = [ordered]@{
            index = $measurement.segments.Count + 1
            state = $state
            start = $start
            end = $end
            energy0 = [long]$a.Energy
            energy1 = [long]$b.Energy
            time0 = [long]$a.Time
            time1 = [long]$b.Time
            iconic = $(if ($reader) { [PowerProbe]::IsIconic($window) })
            app_cpu_100ns = $(if ($reader) { $reader.TotalProcessorTime.Ticks - $cpu0 })
            system_cpu = Get-CpuUsage $system0 $system1
            last_input_ms = [PowerProbe]::LastInput()
            display_state = [PowerProbe]::Display
        }
        $measurement.segments += $segment
        $watts = ($segment.energy1 - $segment.energy0) * 3.6e-6 / ($segment.time1 - $segment.time0)
        [pscustomobject]@{
            state=$state; end=$end; watt=$watts.ToString('R',[Globalization.CultureInfo]::InvariantCulture)
            energy0=$segment.energy0; energy1=$segment.energy1; time0=$segment.time0; time1=$segment.time1
            private=$(if ($reader) { $reader.Refresh(); $reader.PrivateMemorySize64 })
        } | Export-Csv -LiteralPath $raw -Append -Encoding utf8NoBOM
    }
    $measurement.after = Get-Conditions
    $measurement.exit_code = 0
} finally {
    try {
        try { Stop-Reader $reader } finally { Save-Measurement }
    } finally {
        if ($awake) { [void][PowerProbe]::SetThreadExecutionState(2147483648u) }
        [PowerProbe]::Unsubscribe()
    }
}
