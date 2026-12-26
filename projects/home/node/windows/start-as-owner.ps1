param([Parameter(Mandatory)][string]$Folder)
$ErrorActionPreference = 'Stop'

$password = ConvertTo-SecureString $env:OWNER_PASSWORD -AsPlainText -Force
$owner = New-Object System.Management.Automation.PSCredential("$env:COMPUTERNAME\$env:OWNER_NAME", $password)
$output = Join-Path $env:RUNNER_TEMP 'node-tests'
$process = Start-Process powershell `
    -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "$Folder\run-as-owner.ps1" `
    -Credential $owner -LoadUserProfile -WorkingDirectory $Folder -PassThru `
    -RedirectStandardOutput "$output.out" -RedirectStandardError "$output.err"
$null = $process.Handle
$ended = $process.WaitForExit(12 * 60 * 1000)
Get-Content "$output.out", "$output.err"
if (-not $ended) { throw 'the tests take too long' }
exit $process.ExitCode
