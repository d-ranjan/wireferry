# Records the two demo windows (each on its own, even when covered) with one
# ffmpeg, so the two files stay in sync, until video\work\stop.flag appears;
# then stops cleanly (sends "q").
#
#   pwsh -File video\record.ps1 -Name shot3       -> video\clips\shot3-Office.mkv, shot3-Laptop.mkv
#   New-Item video\work\stop.flag                  # to stop

param(
    [Parameter(Mandatory)][string]$Name,
    [string[]]$Windows = @('Office', 'Laptop'),
    [int]$Fps = 30
)

$ffmpeg = 'G:\ClaudeWorkspace\tools\ffmpeg\bin\ffmpeg.exe'
$flag = Join-Path $PSScriptRoot 'work\stop.flag'
$clips = Join-Path $PSScriptRoot 'clips'
Remove-Item $flag -ErrorAction SilentlyContinue

$args_ = [Collections.Generic.List[string]]::new()
$args_.AddRange([string[]]('-hide_banner', '-loglevel', 'error', '-y'))
foreach ($w in $Windows) {
    $args_.AddRange([string[]]('-f', 'gdigrab', '-framerate', "$Fps", '-draw_mouse', '0', '-i', "title=WireFerry ($w)"))
}
for ($i = 0; $i -lt $Windows.Count; $i++) {
    # Quick Sync (Intel graphics) keeps the processor free for the apps being filmed.
    $args_.AddRange([string[]]('-map', "$i", '-c:v', 'h264_qsv', '-global_quality', '18', '-pix_fmt', 'nv12',
        (Join-Path $clips "$Name-$($Windows[$i]).mkv")))
}

$psi = [Diagnostics.ProcessStartInfo]::new($ffmpeg)
foreach ($a in $args_) { $psi.ArgumentList.Add($a) }
$psi.RedirectStandardInput = $true
$psi.UseShellExecute = $false
$p = [Diagnostics.Process]::Start($psi)
Write-Host "recording $Name (pid $($p.Id))"

while (-not $p.HasExited -and -not (Test-Path $flag)) { Start-Sleep -Milliseconds 200 }
if (-not $p.HasExited) {
    $p.StandardInput.Write('q')
    $p.StandardInput.Flush()
    $p.WaitForExit(20000) | Out-Null
}
Remove-Item $flag -ErrorAction SilentlyContinue
Write-Host "stopped, exit $($p.ExitCode)"
