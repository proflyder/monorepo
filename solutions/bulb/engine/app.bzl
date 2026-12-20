def _macos_app_impl(ctx):
    bundle = ctx.actions.declare_directory(ctx.label.name)
    binary = ctx.executable.binary
    ctx.actions.run_shell(
        inputs = [binary, ctx.file.info_plist] + ctx.files.resources,
        outputs = [bundle],
        arguments = [bundle.path, binary.path, ctx.file.info_plist.path, ctx.attr.version] + [f.path for f in ctx.files.resources],
        command = """
set -eu
app="$1"; bin="$2"; plist="$3"; version="$4"
shift 4
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
for res in "$@"; do
  cp -R "$res" "$app/Contents/Resources/"
done
cp "$bin" "$app/Contents/MacOS/bulb-engine"
chmod 755 "$app/Contents/MacOS/bulb-engine"
sed "s/@VERSION@/$version/g" "$plist" > "$app/Contents/Info.plist"
printf 'APPL????' > "$app/Contents/PkgInfo"
if command -v codesign >/dev/null 2>&1; then
  codesign --force --sign - --identifier home.bulb.engine -r='designated => identifier "home.bulb.engine"' "$app"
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
        "resources": attr.label_list(allow_files = True),
        "version": attr.string(mandatory = True),
    },
)

def _macos_saver_impl(ctx):
    bundle = ctx.actions.declare_directory(ctx.label.name)
    library = ctx.file.library
    ctx.actions.run_shell(
        inputs = [library, ctx.file.info_plist],
        outputs = [bundle],
        arguments = [bundle.path, library.path, ctx.file.info_plist.path, ctx.attr.version],
        command = """
set -eu
saver="$1"; lib="$2"; plist="$3"; version="$4"
mkdir -p "$saver/Contents/MacOS" "$saver/Contents/Resources"
cp "$lib" "$saver/Contents/MacOS/Bulb"
chmod 755 "$saver/Contents/MacOS/Bulb"
sed "s/@VERSION@/$version/g" "$plist" > "$saver/Contents/Info.plist"
if command -v install_name_tool >/dev/null 2>&1; then
  install_name_tool -id "@rpath/Bulb" "$saver/Contents/MacOS/Bulb"
fi
if command -v codesign >/dev/null 2>&1; then
  codesign --force --sign - --identifier home.bulb.saver -r='designated => identifier "home.bulb.saver"' "$saver"
fi
""",
        mnemonic = "MacosSaver",
        progress_message = "Bundling %s" % ctx.label.name,
        execution_requirements = {"no-sandbox": "1"},
    )
    return [DefaultInfo(files = depset([bundle]))]

macos_saver = rule(
    implementation = _macos_saver_impl,
    attrs = {
        "info_plist": attr.label(allow_single_file = [".plist"], mandatory = True),
        "library": attr.label(allow_single_file = True, cfg = "target", mandatory = True),
        "version": attr.string(mandatory = True),
    },
)
