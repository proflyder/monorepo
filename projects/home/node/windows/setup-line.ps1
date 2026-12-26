& {
  $ErrorActionPreference = 'Stop';
  $curl = Join-Path $env:SystemRoot 'System32\curl.exe';
  $https = '-fsS', '--proto', '=https', '--proto-redir', '=https', '--connect-timeout', '15';
  $name = ('ghcr.io/proflyder/windows-node-bundle' -split '/', 2)[1];
  $folder = Join-Path $env:TEMP ('agent-hub-' + [guid]::NewGuid());
  $program = Join-Path $folder 'windows-node.exe';
  $null = New-Item -ItemType Directory $folder;
  try {
    $pass = (& $curl $https "https://ghcr.io/token?service=ghcr.io&scope=repository:${name}:pull" | ConvertFrom-Json).token;
    & $curl $https -L -H "Authorization: Bearer $pass" -o $program "https://ghcr.io/v2/$name/blobs/sha256:@PROGRAM@";
    if (-not (Test-Path $program)) { throw 'the download failed, nothing was started' };
    if ((Get-FileHash -Algorithm SHA256 $program).Hash -ne '@PROGRAM@') { throw 'the download is not the program of the release, nothing was started' };
    & $program setup --version @VERSION@ --bundle @BUNDLE@ --node @NODE@
  } finally {
    Remove-Item -Recurse -Force $folder
  }
}
