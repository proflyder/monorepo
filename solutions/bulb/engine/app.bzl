def _macos_app_impl(ctx):
    bundle = ctx.actions.declare_directory(ctx.label.name)
    binary = ctx.executable.binary
    ctx.actions.run_shell(
        inputs = [binary, ctx.file.info_plist],
        outputs = [bundle],
        arguments = [bundle.path, binary.path, ctx.file.info_plist.path, ctx.attr.version],
        command = """
set -eu
app="$1"; bin="$2"; plist="$3"; version="$4"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/bulb-engine"
chmod 755 "$app/Contents/MacOS/bulb-engine"
sed "s/@VERSION@/$version/g" "$plist" > "$app/Contents/Info.plist"
printf 'APPL????' > "$app/Contents/PkgInfo"
if command -v codesign >/dev/null 2>&1; then
  codesign --force --sign - --identifier home.bulb.engine "$app"
fi
""",
        mnemonic = "MacosApp",
        progress_message = "Bundling %s" % ctx.label.name,
        execution_requirements = {"no-sandbox": "1"},
    )
    return [DefaultInfo(files = depset([bundle]))]

macos_app = rule(
    implementation = _macos_app_impl,
    attrs = {
        "binary": attr.label(executable = True, cfg = "target", mandatory = True),
        "info_plist": attr.label(allow_single_file = [".plist"], mandatory = True),
        "version": attr.string(mandatory = True),
    },
)
