#Requires -RunAsAdministrator
[CmdletBinding()]
param(
    [string]$Image = 'ghcr.io/proflyder/windows-logon-provider',
    [string]$StagingDir = 'C:\ProgramData\Home\KompLogon\staged',
    [string]$InstallDir = 'C:\Program Files\Home\KompLogon',
    [string]$LogPath = 'C:\ProgramData\Home\KompLogon\update.log'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$DllName = 'HomeKompLogon.dll'
$Repository = $Image -replace '^ghcr\.io/', ''
$Registry = 'https://ghcr.io'
$TitleAnnotation = 'org.opencontainers.image.title'

function Write-Log {
    param([string]$Message)
    $line = '{0} {1}' -f (Get-Date -Format 'yyyy-MM-ddTHH:mm:ssK'), $Message
    Add-Content -LiteralPath $LogPath -Value $line -Encoding utf8
    Write-Output $line
}

function Get-Sha256 {
    param([string]$Path)
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Get-ChecksumFor {
    param([string]$Sums, [string]$Name)
    foreach ($line in ($Sums -split "`n")) {
        $parts = $line.Trim() -split '\s+', 2
        if ($parts.Count -eq 2 -and $parts[1].TrimStart('*') -eq $Name -and $parts[0] -match '^[0-9a-fA-F]{64}$') {
            return $parts[0].ToLowerInvariant()
        }
    }
    return $null
}

function Get-ReleaseChecksums {
    param([string]$Tag)
    $token = (Invoke-RestMethod -Uri "$Registry/token?scope=repository:${Repository}:pull&service=ghcr.io").token
    $headers = @{ Authorization = "Bearer $token"; Accept = 'application/vnd.oci.image.manifest.v1+json' }
    $manifest = Invoke-RestMethod -Uri "$Registry/v2/$Repository/manifests/$Tag" -Headers $headers
    $layer = $manifest.layers | Where-Object { $_.annotations.$TitleAnnotation -eq 'SHA256SUMS' } | Select-Object -First 1
    if (-not $layer) {
        throw "release $Tag has no SHA256SUMS"
    }
    $headers.Accept = '*/*'
    $response = Invoke-WebRequest -Uri "$Registry/v2/$Repository/blobs/$($layer.digest)" -Headers $headers -UseBasicParsing
    $bytes = $response.Content
    if ($bytes -is [string]) {
        $bytes = [System.Text.Encoding]::UTF8.GetBytes($bytes)
    }
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $actual = 'sha256:' + (($sha.ComputeHash($bytes) | ForEach-Object { $_.ToString('x2') }) -join '')
    if ($actual -ne $layer.digest) {
        throw "SHA256SUMS blob digest mismatch for $Tag"
    }
    return [System.Text.Encoding]::UTF8.GetString($bytes)
}

$installed = Join-Path $InstallDir $DllName
$old = "$installed.old"
if (Test-Path -LiteralPath $old) {
    Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue
}

$stateFile = Join-Path $StagingDir 'staged.json'
$staged = Join-Path $StagingDir $DllName
if (-not (Test-Path -LiteralPath $stateFile) -or -not (Test-Path -LiteralPath $staged)) {
    exit 0
}

try {
    $state = Get-Content -LiteralPath $stateFile -Raw | ConvertFrom-Json
    $tag = [string]$state.version
    if ($tag -notmatch '^v?[0-9]+\.[0-9]+\.[0-9]+$') {
        throw "staged version '$tag' is not a release tag"
    }
    $expected = Get-ChecksumFor -Sums (Get-ReleaseChecksums -Tag $tag) -Name $DllName
    if (-not $expected) {
        throw "SHA256SUMS of $tag has no $DllName"
    }
    $actual = Get-Sha256 -Path $staged
    if ($actual -ne $expected -or $actual -ne ([string]$state.sha256).ToLowerInvariant()) {
        throw "staged $DllName ($actual) does not match the $tag release ($expected)"
    }
    if ((Test-Path -LiteralPath $installed) -and (Get-Sha256 -Path $installed) -eq $expected) {
        Write-Log "$tag already installed"
    } else {
        if (Test-Path -LiteralPath $installed) {
            Move-Item -LiteralPath $installed -Destination $old -Force
        }
        try {
            Copy-Item -LiteralPath $staged -Destination $installed -Force
        } catch {
            if (Test-Path -LiteralPath $old) {
                Move-Item -LiteralPath $old -Destination $installed -Force
            }
            throw
        }
        if ((Get-Sha256 -Path $installed) -ne $expected) {
            Move-Item -LiteralPath $old -Destination $installed -Force
            throw "installed copy of $tag does not match its checksum; previous DLL restored"
        }
        Write-Log "installed $tag ($expected); takes effect on the next logon screen"
    }
    Remove-Item -LiteralPath $staged, $stateFile -Force
} catch {
    Write-Log "apply-staged failed: $($_.Exception.Message)"
    exit 1
}
