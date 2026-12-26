$ErrorActionPreference = 'Stop'

$programs = Join-Path $PSScriptRoot 'programs'
$env:FAKE_T3_BIN = "$programs\fake-t3.exe"
$env:OWNER_NODE_BIN = "$programs\owner-node.exe"
$env:HUB_GUARD_BIN = "$programs\hub-guard.exe"
$env:T3_ADAPTER_BIN = "$programs\t3-adapter.exe"
$env:HUB_RELAY_BIN = "$programs\hub-relay.exe"
$env:T3_ARCHIVE = "$PSScriptRoot\t3.zip"
Set-Location $env:USERPROFILE

whoami
$failed = @()
foreach ($test in Get-ChildItem "$PSScriptRoot\tests\*.exe") {
    Write-Output "::group::$($test.BaseName)"
    cmd /d /c "`"$($test.FullName)`" 2>&1"
    if ($LASTEXITCODE -ne 0) { $failed += $test.BaseName }
    Write-Output '::endgroup::'
}
if ($failed) {
    Write-Output "failed: $($failed -join ', ')"
    exit 1
}
