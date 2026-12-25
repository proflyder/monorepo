#!/usr/bin/env bash
set -euo pipefail

crate_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$crate_dir/../../../.." && pwd)"
generated="$crate_dir/src/generated"
mode="${1:-write}"

protoc="${PROTOC:-$(command -v protoc || true)}"
if [[ -z "$protoc" ]]; then
  echo "generate.sh: protoc not found; set PROTOC or add it to PATH" >&2
  exit 1
fi

scratch="$(mktemp -d "${TMPDIR:-/tmp}/hub-proto-gen.XXXXXX")"
trap 'rm -rf "$scratch"' EXIT
mkdir -p "$scratch/src" "$scratch/out"

(
  cd "$root/packages/proto"
  find hub -name '*.proto' | LC_ALL=C sort > "$scratch/files"
  xargs "$protoc" -I. --include_imports --descriptor_set_out="$scratch/descriptors" < "$scratch/files"
  xargs shasum -a 256 -- < "$scratch/files" > "$scratch/out/sources.sha256"
)

cat > "$scratch/Cargo.toml" <<'EOF'
[package]
name = "hub-proto-generate"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
buffa = "=0.9.2"
buffa-codegen = "=0.9.2"
EOF

cat > "$scratch/src/main.rs" <<'EOF'
use buffa_codegen::{CodeGenConfig, GeneratedFileKind, IncludeMode};
use buffa_codegen::generated::descriptor::FileDescriptorSet;

fn main() {
    let mut args = std::env::args().skip(1);
    let scratch = std::path::PathBuf::from(args.next().expect("scratch directory"));
    let out = scratch.join("out");
    let bytes = std::fs::read(scratch.join("descriptors")).expect("descriptors");
    let set = buffa_codegen::tooling_decode_options()
        .expect("options")
        .decode_from_slice::<FileDescriptorSet>(&bytes)
        .expect("descriptor set");
    let files: Vec<String> = std::fs::read_to_string(scratch.join("files"))
        .expect("files")
        .lines()
        .map(str::to_owned)
        .collect();
    let mut config = CodeGenConfig::default();
    config.generate_views = false;
    config.generate_json = false;
    config.file_per_package = true;
    config.emit_register_fn = false;
    let mut entries = Vec::new();
    for file in buffa_codegen::generate(&set.file, &files, &config).expect("generate") {
        std::fs::write(out.join(&file.name), &file.content).expect("write");
        if file.kind == GeneratedFileKind::PackageMod {
            entries.push((file.name, file.package));
        }
    }
    let tree = buffa_codegen::generate_module_tree(&entries, IncludeMode::Relative(""), false);
    std::fs::write(out.join("mod.rs"), tree).expect("write");
}
EOF

CARGO_TARGET_DIR="$scratch/target" cargo run --quiet --manifest-path "$scratch/Cargo.toml" -- "$scratch"
rustfmt --edition 2024 "$scratch"/out/*.rs

if [[ "$mode" == "--check" ]]; then
  if ! diff -r "$generated" "$scratch/out" >&2; then
    echo "generate.sh: src/generated differs from packages/proto/hub" >&2
    exit 1
  fi
  echo "generate.sh: src/generated is up to date"
else
  rm -rf "$generated"
  cp -R "$scratch/out" "$generated"
fi
