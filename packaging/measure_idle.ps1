# Measure idle CPU and RAM of the Albatross daemon with the
# settings window closed (task 07).
#
# Usage (from the repository root on a machine with a Windows
# desktop session so the daemon can enumerate displays):
#   pwsh -File packaging/measure_idle.ps1

param(
    [string]$Exe = "target\release\albatross-app.exe",
    [int]$SettleSeconds = 5,
    [int]$SampleSeconds = 5
)

# The daemon (no subcommand) starts the daemon loop and the tray.
# The settings window is only created on demand and is not opened
# here, so the measured process is the idle daemon.
$proc = Start-Process -FilePath $Exe -WindowStyle Hidden -PassThru

# Wait for the daemon process to show up.
$deadline = [DateTime]::Now.AddSeconds(10)
while (-not (Get-Process -Id $proc.Id -ErrorAction SilentlyContinue)) {
    if ([DateTime]::Now -gt $deadline) {
        Write-Error "daemon process not found: $Exe"
        exit 1
    }
    Start-Sleep -Milliseconds 250
}

Start-Sleep -Seconds $SettleSeconds

$first = Get-Process -Id $proc.Id
$cpuBefore = $first.TotalProcessorTime

Start-Sleep -Seconds $SampleSeconds

$second = Get-Process -Id $proc.Id
$cpuDelta = $second.TotalProcessorTime - $cpuBefore
$cpuSeconds = $cpuDelta.TotalSeconds
$cpuPct = if ($cpuSeconds -gt 0) { [math]::Min(100, ($cpuSeconds / $SampleSeconds) * 100) } else { 0 }
$ramMb = [math]::Round($second.WorkingSet64 / 1MB, 1)

Write-Output ("idle CPU: {0:N1}% (delta over {1}s)" -f $cpuPct, $SampleSeconds)
Write-Output ("idle RAM (WorkingSet64): {0} MB" -f $ramMb)
