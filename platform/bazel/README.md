# Bazel platform layer

Shared toolchains and platforms for the root `MODULE.bazel`.

- `zig/`: hermetic zig 0.14.1 cc toolchain and the
  `//platform/bazel/zig:<arch>_linux` platforms for the station (Pulsar, BLE
  gateway).
  `aarch64_macos` there is for programs that need only libSystem and the stubs in
  `_MACOS_LIBRARIES`: no other frameworks, no C++, no dylibs.
- `windows/`: the `x86_64_windows` platform for the Windows logon provider.
- `rust/musl_binary.bzl`, `oci/`: static musl binaries and service images;
  `//platform/bazel:linux_amd64` is the image target platform.
- `downloader.cfg`: download rewrites through Nexus in CI.

App BUILD files carry no machine-specific or absolute toolchain paths. A change
under `zig/**` or `windows/**` selects only the native units; anything else in
`platform/bazel/**` selects all units.

## Code notes

- `downloader.cfg`: Maven Central and Google Maven each go to their own proxy,
  not through the `maven-public` group. Some coordinates exist in both with
  different bytes, and the group would serve a copy other than the one
  `maven_install.json` pins. The `maven.google.com` rules split by prefix: only
  Google groups (`androidx`, `com/android`, `com/google/android`,
  `com/google/firebase`, `com/google/gms`, ...) go to Google Maven. Other URLs
  that modules (rules_android, rules_robolectric) try on Google Maven first are
  rewritten to Maven Central; otherwise each such artifact was a 404 in
  `google-maven` (about 230 per Android job). A new Google group outside the
  list fails to download and must be added to both Google Maven rules.
- `zig/repositories.bzl`, macOS wrapper: rustc's `-mmacosx-version-min` is dropped
  because the pinned target already has it, `-oso_prefix` because zig does not know
  it and it only shortens debug paths. Zig 0.14 also rejects
  `-exported_symbols_list`, so proc macros and dylibs cannot be linked for macOS.
- `zig/repositories.bzl`, `_MACOS_LIBRARIES`: zig has no Apple SDK. The stubs name the
  system library and the symbols our crates call, so the linker can record them.
  When a crate calls another one, the link fails with its name: add it here.
- `zig/repositories.bzl`, `_MACOS_EXTRA`: assembly for macOS is compiled without `.cfi_*`.
  The linker of zig 0.14 crashes on unwind records of functions that have only a
  local label, as in `aws-lc-sys`. Assembly never panics, so only backtraces that start
  inside it get shorter.
- `zig/repositories.bzl`: `ctx.os.name` on macOS is `mac os x`, not the spelling
  in the zig archive name. `nm`/`gcov` are unused, but Bazel needs a valid path.
