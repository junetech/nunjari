# Exercise the measurement helpers without a power meter, a window or a running reader.
#requires -Version 7.0
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$tools = Join-Path $PSScriptRoot '../release_tools'
Add-Type -Path "$tools/PowerProbe.cs"

# Load only function definitions. Running the script itself would start a measurement.
$errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile(
    "$tools/measure.ps1", [ref]$null, [ref]$errors)
if ($errors) { throw ($errors -join [Environment]::NewLine) }
foreach ($statement in $ast.EndBlock.Statements) {
    if ($statement -is [Management.Automation.Language.FunctionDefinitionAst]) {
        . ([scriptblock]::Create($statement.Extent.Text))
    }
}

$first = @{ Busy = 50L; Total = 200L; LogicalProcessors = 4; Unavailable = $null }
$last = @{ Busy = 55L; Total = 300L; LogicalProcessors = 4; Unavailable = $null }
$cpu = Get-CpuUsage $first $last
if ($cpu.one_cpu_percent -ne 20 -or $cpu.busy_100ns -ne 5 -or $cpu.total_100ns -ne 100) {
    throw 'Expected the change in CPU counters over one interval'
}
foreach ($count in 4,24) {
    $first.LogicalProcessors = $last.LogicalProcessors = $count
    $last.Total = $first.Total + 100 * $count
    foreach ($busy in 0,100,150,($count * 100)) {
        $last.Busy = $first.Busy + $busy
        $cpu = Get-CpuUsage $first $last
        if ($cpu.one_cpu_percent -ne $busy -or $cpu.logical_processors -ne $count) {
            throw 'One fully busy logical processor must always count as 100%'
        }
    }
}
if ($null -ne (Get-CpuUsage $first $first).one_cpu_percent) { throw 'Counters did not advance' }
$last.LogicalProcessors = 4
if ($null -ne (Get-CpuUsage $first $last).one_cpu_percent) { throw 'Processor count changed' }
$last.Unavailable = 'Query failed'
if ((Get-CpuUsage $first $last).unavailable -ne 'Query failed') { throw 'Missing reason' }

class FakeReader {
    [bool] $HasExited
    [bool] $TimedOut
    [int] $ExitCode
    [bool] CloseMainWindow() { return $true }
    [bool] WaitForExit([int] $timeout) { return !$this.TimedOut }
    [void] WaitForExit() {}
    [void] Kill() { $this.ExitCode = -1 }
}

$measurement = @{ segments = @(1,2,3); reader_stops = @() }
Stop-Reader $null
Stop-Reader ([FakeReader]::new())
$measurement.segments += 4,5,6
Stop-Reader ([FakeReader]@{ TimedOut = $true })
Stop-Reader ([FakeReader]@{ HasExited = $true })
$stops = $measurement.reader_stops
if (($stops.method -join ',') -ne 'closed,killed,already_exited' -or
    ($stops.after_segment -join ',') -ne '3,6,6' -or ($stops.exit_code -join ',') -ne '0,-1,0') {
    throw 'Wrong shutdown records'
}
