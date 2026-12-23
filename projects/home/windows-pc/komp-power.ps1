#requires -Version 5.1
Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'

$LightDir = Join-Path $env:ProgramFiles 'Home\KompLight'
$LightHelper = Join-Path $LightDir 'komp-light.exe'
$TrustedSids = @('S-1-5-18', 'S-1-5-32-544')
$WriteMask = 0x500D0156

function Test-AdminOnlyAcl {
    param($Acl)
    $sidType = [Security.Principal.SecurityIdentifier]
    if ($TrustedSids -notcontains $Acl.GetOwner($sidType).Value) {
        return $false
    }
    foreach ($rule in $Acl.GetAccessRules($true, $true, $sidType)) {
        if ($rule.AccessControlType -ne [Security.AccessControl.AccessControlType]::Allow) {
            continue
        }
        if ($TrustedSids -contains $rule.IdentityReference.Value) {
            continue
        }
        if (([int]$rule.FileSystemRights -band $WriteMask) -ne 0) {
            return $false
        }
    }
    return $true
}

function Invoke-KompLight {
    param([string]$Action)
    if (-not [IO.File]::Exists($LightHelper)) {
        [Console]::Error.WriteLine('komp-power: light helper is not installed, run install-light.ps1')
        exit 1
    }
    $trusted = (Test-AdminOnlyAcl ([IO.Directory]::GetAccessControl($LightDir))) -and
        (Test-AdminOnlyAcl ([IO.File]::GetAccessControl($LightHelper)))
    if (-not $trusted) {
        [Console]::Error.WriteLine('komp-power: light helper is writable by other users, refusing to run it')
        exit 1
    }
    & $LightHelper $Action
    exit $LASTEXITCODE
}

$requested = [string]::Empty
if ($null -ne $env:SSH_ORIGINAL_COMMAND) {
    $requested = $env:SSH_ORIGINAL_COMMAND.Trim()
}

if ($requested -ceq 'shutdown') {
    & shutdown.exe /s /t 60 /c 'Рикардо: выключение через минуту'
    exit $LASTEXITCODE
}

if ($requested -ceq 'cancel') {
    & shutdown.exe /a
    exit $LASTEXITCODE
}

if ($requested -ceq 'lock') {
    & schtasks.exe /run /tn '\Home\KompLock'
    exit $LASTEXITCODE
}

if ($requested -ceq 'light-on') {
    Invoke-KompLight 'on'
}

if ($requested -ceq 'light-off') {
    Invoke-KompLight 'off'
}

if ($requested -ceq 'light-status') {
    Invoke-KompLight 'status'
}

if ($requested -ceq 'status') {
    $shellSessions = @(
        Get-Process -Name explorer -ErrorAction SilentlyContinue |
            ForEach-Object { $_.SessionId }
    )
    $logonSessions = @(
        Get-Process -Name LogonUI -ErrorAction SilentlyContinue |
            ForEach-Object { $_.SessionId }
    )
    $locked = $false
    if ($logonSessions.Count -gt 0) {
        if (-not $shellSessions) {
            $locked = $true
        }
        foreach ($session in $logonSessions) {
            if ($shellSessions -contains $session) {
                $locked = $true
            }
        }
    }
    if ($locked) {
        'locked'
    } else {
        'unlocked'
    }
    exit 0
}

[Console]::Error.WriteLine('komp-power: only "shutdown", "cancel", "lock", "status", "light-on", "light-off" and "light-status" are allowed')
exit 1
