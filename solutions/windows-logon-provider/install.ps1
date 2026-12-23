#Requires -RunAsAdministrator
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$ServiceUrl,
    [Parameter(Mandatory = $true)]
    [string]$Machine,
    [Parameter(Mandatory = $true)]
    [string]$UserName,
    [string]$Domain = '.',
    [string]$SourceDir = (Join-Path $PSScriptRoot 'out'),
    [string]$EnginePath = (Join-Path $env:LOCALAPPDATA 'Programs\Bulb\bulb-engine.exe')
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$ProviderClsid = '{9459CCEA-4CCC-4435-89BF-E0E132E0C27F}'
$ProviderName = 'Home komp logon provider'
$DllName = 'HomeKompLogon.dll'
$ConfigKey = 'HKLM:\SOFTWARE\Home\KompLogon'
$InstallDir = 'C:\Program Files\Home\KompLogon'
$DataDir = 'C:\ProgramData\Home\KompLogon'
$ClassesKey = "HKLM:\SOFTWARE\Classes\CLSID\$ProviderClsid"
$InprocKey = "$ClassesKey\InprocServer32"
$CredentialProvidersKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\Credential Providers'
$ProviderKey = "$CredentialProvidersKey\$ProviderClsid"

function Set-AclStrict {
    param([string]$Path, [string[]]$Arguments)
    & icacls.exe $Path @Arguments | Out-Null
    if ($LASTEXITCODE -ne 0) {
        throw "icacls.exe failed for $Path (exit $LASTEXITCODE)"
    }
}

if ($Machine -cnotmatch '^[a-z0-9-]{1,32}$') {
    throw "Machine must match ^[a-z0-9-]{1,32}$"
}
if ($ServiceUrl -notmatch '^https?://[A-Za-z0-9._:\[\]-]+(/[^?#\s]*)?$') {
    throw "ServiceUrl must look like http://host:port (no userinfo, query or fragment)"
}
if ($UserName -notmatch '^[^\x00-\x20\x7F\\"@]+\z' -or [Text.Encoding]::UTF8.GetByteCount($UserName) -gt 256) {
    throw 'UserName must be 1 to 256 bytes without whitespace, control characters, "\", "@" or quotes'
}
if ($Domain -notmatch '^[^\x00-\x20\x7F\\"]+\z' -or [Text.Encoding]::UTF8.GetByteCount($Domain) -gt 256) {
    throw 'Domain must be "." or 1 to 256 bytes without whitespace, control characters, "\" or quotes'
}

$sourceDll = Join-Path $SourceDir $DllName
if (-not (Test-Path -LiteralPath $sourceDll -PathType Leaf)) {
    throw "DLL not found: $sourceDll (build it first with build.sh)"
}

if (-not (Test-Path -LiteralPath $EnginePath -PathType Leaf)) {
    throw "bulb-engine.exe not found: $EnginePath (install Bulb first or pass -EnginePath); apply-staged.ps1 verifies releases with it"
}

New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
Copy-Item -LiteralPath $EnginePath -Destination (Join-Path $InstallDir 'bulb-engine.exe') -Force
$installedDll = Join-Path $InstallDir $DllName
try {
    Copy-Item -LiteralPath $sourceDll -Destination $installedDll -Force -ErrorAction Stop
} catch {
    throw ("Could not replace $installedDll : $($_.Exception.Message). " +
           'Log off (so LogonUI is not running) and retry, or run uninstall.ps1 first.')
}

Set-AclStrict -Path $InstallDir -Arguments @(
    '/inheritance:r',
    '/grant:r', '*S-1-5-18:(OI)(CI)F',
    '/grant:r', '*S-1-5-32-544:(OI)(CI)F',
    '/grant:r', '*S-1-5-32-545:(OI)(CI)RX'
)

New-Item -ItemType Directory -Path $DataDir -Force | Out-Null
Set-AclStrict -Path $DataDir -Arguments @(
    '/inheritance:r',
    '/grant:r', '*S-1-5-18:(OI)(CI)F',
    '/grant:r', '*S-1-5-32-544:(OI)(CI)F'
)

$StagingDir = Join-Path $DataDir 'staged'
New-Item -ItemType Directory -Path $StagingDir -Force | Out-Null
if ((Get-Item -LiteralPath $StagingDir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
    throw "$StagingDir is a link; remove it and run install.ps1 again"
}
Set-AclStrict -Path $StagingDir -Arguments @(
    '/inheritance:r',
    '/grant:r', '*S-1-5-18:(OI)(CI)F',
    '/grant:r', '*S-1-5-32-544:(OI)(CI)F',
    '/grant:r', '*S-1-5-32-545:(OI)(CI)M'
)

$applier = Join-Path $InstallDir 'apply-staged.ps1'
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'apply-staged.ps1') -Destination $applier -Force
$action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument "-NoProfile -ExecutionPolicy Bypass -File `"$applier`""
$trigger = New-ScheduledTaskTrigger -AtStartup
$trigger.Delay = 'PT2M'
$principal = New-ScheduledTaskPrincipal -UserId 'SYSTEM' -RunLevel Highest
$settings = New-ScheduledTaskSettingsSet -StartWhenAvailable -ExecutionTimeLimit (New-TimeSpan -Hours 3)
Register-ScheduledTask -TaskName 'HomeKompLogonApplyStaged' -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Force | Out-Null

New-Item -Path $ConfigKey -Force | Out-Null
Set-ItemProperty -Path $ConfigKey -Name 'ServiceUrl' -Value $ServiceUrl -Type String
Set-ItemProperty -Path $ConfigKey -Name 'Machine' -Value $Machine -Type String
Set-ItemProperty -Path $ConfigKey -Name 'UserName' -Value $UserName -Type String
Set-ItemProperty -Path $ConfigKey -Name 'Domain' -Value $Domain -Type String

Set-ItemProperty -Path $ConfigKey -Name 'FailCount' -Value 0 -Type DWord
Set-ItemProperty -Path $ConfigKey -Name 'Disabled' -Value 0 -Type DWord

New-Item -Path $ClassesKey -Force | Out-Null
Set-ItemProperty -Path $ClassesKey -Name '(default)' -Value $ProviderName -Type String
New-Item -Path $InprocKey -Force | Out-Null
Set-ItemProperty -Path $InprocKey -Name '(default)' -Value $installedDll -Type String
Set-ItemProperty -Path $InprocKey -Name 'ThreadingModel' -Value 'Apartment' -Type String

New-Item -Path $ProviderKey -Force | Out-Null
Set-ItemProperty -Path $ProviderKey -Name '(default)' -Value $ProviderName -Type String

Write-Output 'Home komp logon provider installed.'
Write-Output "  CLSID:      $ProviderClsid"
Write-Output "  DLL:        $installedDll"
Write-Output "  Config:     $ConfigKey"
Write-Output "  ServiceUrl: $ServiceUrl"
Write-Output "  Account:    $Domain\$UserName (machine $Machine)"
Write-Output ''
Write-Output 'Next: set-secret.ps1 writes the DPAPI-protected password and key.'
Write-Output 'Then log off (or lock) and check status.ps1 / logon.log.'
Write-Output 'Updates: bulb-engine with [update] logon_provider = true stages new releases;'
Write-Output 'the HomeKompLogonApplyStaged task installs them at the next boot.'
