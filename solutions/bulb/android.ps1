$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
foreach($pair in @(@('aarch64-linux-android','arm64-v8a'),@('x86_64-linux-android','x86_64'))){
   $triple=$pair[0]
   cargo rustc --release --locked --lib --target $triple --crate-type staticlib
   if($LASTEXITCODE){throw "Cannot build $triple"}
   New-Item -ItemType Directory -Force "android/prebuilt/$($pair[1])" | Out-Null
   Copy-Item "target/$triple/release/libbulb.a" "android/prebuilt/$($pair[1])/"
}
New-Item -ItemType Directory -Force android/src/main/assets/bulb | Out-Null
Copy-Item dist/tide.vert,dist/tide.frag,dist/ribbon.vert,dist/ribbon.frag,dist/spill.vert,dist/spill.frag android/src/main/assets/bulb/
Copy-Item include/bulb.h android/src/main/cpp/
