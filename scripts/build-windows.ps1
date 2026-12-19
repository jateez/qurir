# Build or test qurir natively on Windows from the WSL source tree.
#
#   powershell -File scripts\build-windows.ps1              release build (default)
#   powershell -File scripts\build-windows.ps1 -Mode test   run the app tests
#   powershell -File scripts\build-windows.ps1 -Mode clippy lint the app
#   powershell -File scripts\build-windows.ps1 -Mode check
#   powershell -File scripts\build-windows.ps1 -Mode build  debug build
#   powershell -File scripts\build-windows.ps1 -Mode bench  time a redraw with big content (release)
#
# The app lands in %LOCALAPPDATA%\qurir-build\target\release\qurir.exe.
# Build output stays on the Windows disk: building into a \\wsl.localhost
# path is slow. Crates WSL already downloaded are copied over first, so
# they aren't downloaded twice.
param([ValidateSet("release", "build", "check", "test", "clippy", "bench")][string]$Mode = "release")

$src = Split-Path -Parent $PSScriptRoot
$wslCargo = "\\wsl.localhost\Ubuntu\home\$env:USERNAME\.cargo\registry\cache"
$winCargo = "$env:USERPROFILE\.cargo\registry\cache"
if (Test-Path $wslCargo) {
    Get-ChildItem $wslCargo -Directory | ForEach-Object {
        robocopy $_.FullName "$winCargo\$($_.Name)" *.crate /XC /XN /XO /NFL /NDL /NJH /NJS /NP | Out-Null
    }
}

$env:CARGO_TARGET_DIR = "$env:LOCALAPPDATA\qurir-build\target"
$cargo = "$env:USERPROFILE\.cargo\bin\cargo.exe"
[string[]]$cmd = switch ($Mode) {
    "release" { "build", "--release" }
    "clippy" { "clippy", "--all-targets" }
    "bench" { "test", "--release" }
    default { $Mode }
}
[string[]]$after = if ($Mode -eq "bench") { "frame_cost", "--", "--ignored", "--nocapture" } else { @() }

& $cargo @cmd --manifest-path "$src\Cargo.toml" -p qurir @after
if ($LASTEXITCODE -eq 0 -and $Mode -eq "release") {
    Write-Host "`nBuilt: $env:CARGO_TARGET_DIR\release\qurir.exe"
}
exit $LASTEXITCODE
