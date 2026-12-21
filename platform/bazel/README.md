# Bazel platform layer

Shared toolchains and platforms for the root `MODULE.bazel`.

- `zig/`: hermetic zig 0.14.1 cc toolchain and the
  `//platform/bazel/zig:<arch>_linux` platforms for the station (Pulsar, BLE
  gateway).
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
- `zig/repositories.bzl`: `ctx.os.name` on macOS is `mac os x`, not the spelling
  in the zig archive name. `nm`/`gcov` are unused, but Bazel needs a valid path.
