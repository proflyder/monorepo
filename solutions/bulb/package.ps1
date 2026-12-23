$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
Copy-Item "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" dist/
Copy-Item target/release/bulb.dll,target/release/libbulb.dll.a dist/
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$base = (Get-Location).Path
$zipPath = Join-Path $base 'dist/Bulb-0.3.2.zip'
$dest = [System.IO.File]::Open($zipPath,[System.IO.FileMode]::Create)
$zip = New-Object System.IO.Compression.ZipArchive($dest,[System.IO.Compression.ZipArchiveMode]::Create)
try {
    $files = Get-ChildItem -File -Path '*.md','android.ps1','android/*.kt','android/*.kts','android/*.pro','android/prebuilt/*/*.a','android/src/main/AndroidManifest.xml','android/src/main/assets/bulb/*','android/src/main/cpp/*','android/src/main/java/app/bulb/*.kt','dist/Bulb-View.html','dist/Tracks.png','Cargo.*','build.cjs','package.ps1','concept.png','web/*','src/*','shaders/*','include/*','tests/*','presentation/*.woff2','presentation/font-license.txt','dist/Bulb-Player.html','dist/bulb.mjs','dist/COPYRIGHT-library.html','dist/bulb.dll','dist/libbulb.dll.a'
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
    foreach ($name in 'dist/Bulb-Player.html','dist/bulb.dll','src/lib.rs','shaders/tide.wgsl','web/engine.js','README.md') {
        if (!$check.GetEntry($name)) {throw "Missing $name"}
    }
    Write-Output "Checked $($check.Entries.Count) entries"
} finally { $check.Dispose() }

