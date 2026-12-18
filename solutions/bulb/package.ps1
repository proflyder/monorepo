$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$metadata = cargo metadata --format-version 1 --manifest-path native/Cargo.toml --locked --filter-platform x86_64-pc-windows-gnu | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve metadata' }
$notices = foreach ($dep in $metadata.packages) {
    if (!$dep.source) { continue }
    "===== $($dep.name) $($dep.version) | $($dep.license) | https://crates.io/crates/$($dep.name)/$($dep.version) ====="
    $dep.repository
    $dir = Split-Path $dep.manifest_path
    foreach ($file in Get-ChildItem -LiteralPath $dir -File | Where-Object Name -Match '^(LICENSE|NOTICE|COPYING|UNLICENSE)') {
        $file.Name
        Get-Content $file.FullName -Raw -Encoding UTF8
    }
}
$notices | Set-Content dist/THIRD-PARTY.txt -Encoding UTF8
Copy-Item "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" dist/
Copy-Item native/target/release/bulb-native.exe dist/
Copy-Item target/release/bulb.dll,target/release/libbulb.dll.a dist/
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$base = (Get-Location).Path
$zipPath = Join-Path $base 'dist/Bulb-0.3.2.zip'
$dest = [System.IO.File]::Open($zipPath,[System.IO.FileMode]::Create)
$zip = New-Object System.IO.Compression.ZipArchive($dest,[System.IO.Compression.ZipArchiveMode]::Create)
try {
    $files = Get-ChildItem -File -Path '*.md','android.ps1','android/*.kt','android/*.kts','android/*.pro','android/prebuilt/*/*.a','android/src/main/AndroidManifest.xml','android/src/main/assets/bulb/*','android/src/main/cpp/*','android/src/main/java/app/bulb/*.kt','dist/Bulb-View.html','dist/Tracks.png','Cargo.*','build.cjs','package.ps1','measurements.csv','concept.png','web/*','src/*','shaders/*','include/*','tests/*','native/src/*','native/Cargo.*','native/README.md','presentation/*.woff2','presentation/font-license.txt','dist/Bulb-Player.html','dist/bulb.mjs','dist/THIRD-PARTY.txt','dist/COPYRIGHT-library.html','dist/bulb.dll','dist/libbulb.dll.a','dist/bulb-native.exe'
    foreach ($file in $files) {
        $name=$file.FullName.Substring($base.Length+1).Replace('\','/')
        [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip,$file.FullName,$name) | Out-Null
    }
} finally {
    $zip.Dispose()
    $dest.Dispose()
}
$check=[System.IO.Compression.ZipFile]::OpenRead($zipPath)
try {
    foreach ($name in 'dist/Bulb-Player.html','dist/bulb.dll','dist/bulb-native.exe','src/lib.rs','native/src/main.rs','shaders/tide.wgsl','web/engine.js','README.md') {
        if (!$check.GetEntry($name)) {throw "Missing $name"}
    }
    Write-Output "Checked $($check.Entries.Count) entries"
} finally { $check.Dispose() }

