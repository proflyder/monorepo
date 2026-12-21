---
name: bulb-install
description: Builds the macOS Bulb.app with the local code signing identity, installs it into /Applications and restarts the engine. Use when asked to install, update, reinstall or restart Bulb on the Mac, or when Bulb lost the screen and audio recording permission. Not for the Windows build or wallpaper packaging (solutions/bulb/engine/README.md).
---

# Install Bulb on macOS

Details and why: [solutions/bulb/engine/README.md](../../../solutions/bulb/engine/README.md) ("Install on macOS",
"Signing on macOS").

1. Check the identity: `security find-identity -v -p codesigning` lists `Bulb Local Code Signing`
   without `CSSMERR_`. Without it the build is ad-hoc and TCC forgets the permission on every reinstall.
2. Build: `bazel build -c opt --action_env=BULB_SIGN_IDENTITY="Bulb Local Code Signing" //solutions/bulb/engine:Bulb.app`.
3. Install: `ditto bazel-bin/solutions/bulb/engine/Bulb.app /Applications/Bulb.app` (replace the old
   bundle first), then `/Applications/Bulb.app/Contents/MacOS/bulb-engine install`.
4. Restart: `launchctl kickstart -k gui/$(id -u)/home.bulb.engine`.
5. Verify: `codesign -dv /Applications/Bulb.app` shows the identity, not `adhoc`.
6. Logs: `~/Library/Logs/bulb-engine.stderr.log`. If audio stays off, grant Screen & System Audio
   Recording once; the engine picks it up within 10 s.
7. Clean the Bazel output base if this was a throwaway worktree.
