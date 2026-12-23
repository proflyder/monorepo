#Requires -RunAsAdministrator
[CmdletBinding()]
param(
    [string]$Image = 'ghcr.io/proflyder/windows-logon-provider',
    [string]$StagingDir = 'C:\ProgramData\Home\KompLogon\staged',
    [string]$InstallDir = 'C:\Program Files\Home\KompLogon',
    [string]$WorkDir = 'C:\ProgramData\Home\KompLogon\apply',
    [string]$LogPath = 'C:\ProgramData\Home\KompLogon\update.log',
    [int]$NetworkWaitSeconds = 900,
    [int]$RetrySeconds = 15,
    [int]$Attempts = 7,
    [int]$AttemptSeconds = 600
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$DllName = 'HomeKompLogon.dll'
$Repository = $Image -replace '^ghcr\.io/', ''
$Registry = 'https://ghcr.io'
$TitleAnnotation = 'org.opencontainers.image.title'
$VerifierName = 'bulb-engine.exe'
$InstalledStateName = 'installed.json'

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

function Assert-NotLink {
    param([string]$Path)
    if ((Get-Item -LiteralPath $Path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "$Path is a link"
    }
}

function Remove-WorkDir {
    if (Test-Path -LiteralPath $WorkDir) {
        Remove-Item -LiteralPath $WorkDir -Recurse -Force
    }
}

function Copy-Staged {
    param([string[]]$Names)
    Remove-WorkDir
    New-Item -ItemType Directory -Path $WorkDir | Out-Null
    Assert-NotLink -Path $StagingDir
    foreach ($name in $Names) {
        $source = Join-Path $StagingDir $name
        Assert-NotLink -Path $source
        Copy-Item -LiteralPath $source -Destination (Join-Path $WorkDir $name)
    }
}

function Test-Installed {
    param([string]$Tag, [string]$Sha256)
    if (-not (Test-Path -LiteralPath $installedState) -or -not (Test-Path -LiteralPath $installed)) {
        return $false
    }
    $recorded = Get-Content -LiteralPath $installedState -Raw | ConvertFrom-Json
    return ($recorded.version -eq $Tag -and $recorded.sha256 -eq $Sha256 -and (Get-Sha256 -Path $installed) -eq $Sha256)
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

function ConvertTo-ReleaseVersion {
    param([string]$Tag)
    if ($Tag -notmatch '^v?([0-9]+)\.([0-9]+)\.([0-9]+)$') {
        return $null
    }
    return [version]::new([int]$Matches[1], [int]$Matches[2], [int]$Matches[3])
}

function Test-Downgrade {
    param([string]$Staged, [string]$Installed)
    $next = ConvertTo-ReleaseVersion -Tag $Staged
    $current = ConvertTo-ReleaseVersion -Tag $Installed
    return ($null -ne $next -and $null -ne $current -and $next -lt $current)
}

function Wait-Registry {
    $deadline = (Get-Date).AddSeconds($NetworkWaitSeconds)
    while ($true) {
        try {
            Invoke-WebRequest -Uri "$Registry/token?scope=repository:${Repository}:pull&service=ghcr.io" -UseBasicParsing -TimeoutSec 20 | Out-Null
            return
        } catch {
            if ((Get-Date) -ge $deadline) {
                throw "registry unreachable for $NetworkWaitSeconds s: $($_.Exception.Message)"
            }
            Start-Sleep -Seconds $RetrySeconds
        }
    }
}

function Assert-Provenance {
    param([string]$Path, [string]$Name)
    $verifier = Join-Path $InstallDir $VerifierName
    if (-not (Test-Path -LiteralPath $verifier -PathType Leaf)) {
        throw "$verifier is missing; rerun install.ps1 to place the release verifier"
    }
    $out = Join-Path $WorkDir 'verify.out'
    $err = Join-Path $WorkDir 'verify.err'
    $process = Start-Process -FilePath $verifier -ArgumentList @('verify-release', "`"$Path`"", '--name', $Name) -Wait -PassThru -NoNewWindow -RedirectStandardOutput $out -RedirectStandardError $err
    $detail = ((Get-Content -LiteralPath $out, $err -Raw -ErrorAction SilentlyContinue) -join ' ').Trim()
    if ($process.ExitCode -ne 0) {
        throw "$Name failed signed provenance verification (exit $($process.ExitCode)): $detail"
    }
    Write-Log "verified: $detail"
}

function Install-Staged {
    Copy-Staged -Names $StateName, $DllName
    $stateFile = Join-Path $WorkDir $StateName
    $staged = Join-Path $WorkDir $DllName
    $state = Get-Content -LiteralPath $stateFile -Raw | ConvertFrom-Json
    $tag = [string]$state.version
    if ($tag -notmatch '^v?[0-9]+\.[0-9]+\.[0-9]+$') {
        throw "staged version '$tag' is not a release tag"
    }
    if (Test-Installed -Tag $tag -Sha256 (Get-Sha256 -Path $staged)) {
        return
    }
    if (Test-Path -LiteralPath $installedState) {
        $current = [string](Get-Content -LiteralPath $installedState -Raw | ConvertFrom-Json).version
        if (Test-Downgrade -Staged $tag -Installed $current) {
            Write-Log "refusing to downgrade $current to $tag"
            return
        }
    }
    Wait-Registry
    $expected = Get-ChecksumFor -Sums (Get-ReleaseChecksums -Tag $tag) -Name $DllName
    if (-not $expected) {
        throw "SHA256SUMS of $tag has no $DllName"
    }
    $actual = Get-Sha256 -Path $staged
    if ($actual -ne $expected -or $actual -ne ([string]$state.sha256).ToLowerInvariant()) {
        throw "staged $DllName ($actual) does not match the $tag release ($expected)"
    }
    Assert-Provenance -Path $staged -Name $DllName
    if ((Test-Path -LiteralPath $installed) -and (Get-Sha256 -Path $installed) -eq $expected) {
        Write-Log "$tag already installed"
    } else {
        if (Test-Path -LiteralPath $installed) {
            Move-Item -LiteralPath $installed -Destination $old -Force
        }
        try {
            Copy-Item -LiteralPath $staged -Destination $installed -Force
            if ((Get-Sha256 -Path $installed) -ne $expected) {
                throw "installed copy of $tag does not match its checksum"
            }
        } catch {
            if (Test-Path -LiteralPath $installed) {
                Remove-Item -LiteralPath $installed -Force
            }
            if (Test-Path -LiteralPath $old) {
                Move-Item -LiteralPath $old -Destination $installed -Force
            }
            throw
        }
        Write-Log "installed $tag ($expected); takes effect on the next logon screen"
    }
    @{ version = $tag; sha256 = $expected } | ConvertTo-Json | Set-Content -LiteralPath $installedState -Encoding utf8
}

$installed = Join-Path $InstallDir $DllName
$installedState = Join-Path $InstallDir $InstalledStateName
$old = "$installed.old"
if (Test-Path -LiteralPath $old) {
    Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue
}

$StateName = 'staged.json'
if (-not (Test-Path -LiteralPath (Join-Path $StagingDir $StateName)) -or -not (Test-Path -LiteralPath (Join-Path $StagingDir $DllName))) {
    exit 0
}

for ($attempt = 1; ; $attempt++) {
    try {
        Install-Staged
        exit 0
    } catch {
        Write-Log "apply-staged attempt $attempt of $Attempts failed: $($_.Exception.Message)"
    } finally {
        Remove-WorkDir
    }
    if ($attempt -ge $Attempts) {
        exit 1
    }
    Start-Sleep -Seconds $AttemptSeconds
}
