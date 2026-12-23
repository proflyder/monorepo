#Requires -RunAsAdministrator
[CmdletBinding()]
param(
    [switch]$KeepSecret
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$ProviderClsid = '{9459CCEA-4CCC-4435-89BF-E0E132E0C27F}'
$DllName = 'HomeKompLogon.dll'
$InstallDir = 'C:\Program Files\Home\KompLogon'
$DataDir = 'C:\ProgramData\Home\KompLogon'
$ClassesKey = "HKLM:\SOFTWARE\Classes\CLSID\$ProviderClsid"
$CredentialProvidersKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\Credential Providers'
$ProviderKey = "$CredentialProvidersKey\$ProviderClsid"

if (Test-Path -LiteralPath $ProviderKey) {
    Remove-Item -LiteralPath $ProviderKey -Recurse -Force
    Write-Output "Removed $ProviderKey"
} else {
    Write-Output "Not registered: $ProviderKey"
}

if (Test-Path -LiteralPath $ClassesKey) {
    Remove-Item -LiteralPath $ClassesKey -Recurse -Force
    Write-Output "Removed $ClassesKey"
} else {
    Write-Output "Not registered: $ClassesKey"
}

if (Get-ScheduledTask -TaskName 'HomeKompLogonApplyStaged' -ErrorAction SilentlyContinue) {
    Unregister-ScheduledTask -TaskName 'HomeKompLogonApplyStaged' -Confirm:$false
    Write-Output 'Removed task HomeKompLogonApplyStaged'
}
foreach ($leftover in @((Join-Path $InstallDir 'apply-staged.ps1'), (Join-Path $InstallDir 'bulb-engine.exe'), (Join-Path $DataDir 'staged'), (Join-Path $DataDir 'apply'))) {
    if (Test-Path -LiteralPath $leftover) {
        Remove-Item -LiteralPath $leftover -Recurse -Force -ErrorAction SilentlyContinue
    }
}

$installedDll = Join-Path $InstallDir $DllName
if (Test-Path -LiteralPath $installedDll) {
    try {
        Remove-Item -LiteralPath $installedDll -Force -ErrorAction Stop
        Write-Output "Removed $installedDll"
    } catch {
        Write-Warning "Could not delete $installedDll (in use?). It is unregistered and inert."
    }
}

if (-not $KeepSecret) {
    $secretPath = Join-Path $DataDir 'secret.bin'
    if (Test-Path -LiteralPath $secretPath) {
        Remove-Item -LiteralPath $secretPath -Force
        Write-Output "Removed $secretPath"
    }
}

Write-Output 'Uninstalled. Logs kept in C:\ProgramData\Home\KompLogon.'
