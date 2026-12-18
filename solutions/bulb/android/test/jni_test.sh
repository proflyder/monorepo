#!/usr/bin/env bash
set -euo pipefail

machine() {
  od -An -tu2 -j18 -N2 "$1" | tr -d ' '
}

expect_library() {
  local library="$1" expected_machine="$2"
  [[ "$(head -c4 "$library" | od -An -c | tr -d ' ')" == "177ELF" ]] || {
    echo "$library is not an ELF file" >&2
    exit 1
  }
  [[ "$(machine "$library")" == "$expected_machine" ]] || {
    echo "$library: e_machine $(machine "$library"), expected $expected_machine" >&2
    exit 1
  }
  for symbol in create gainNative closeNative resetNative pushNative controlsNative sampleNative; do
    grep -q "Java_app_bulb_Motion_${symbol}" "$library" || {
      echo "$library does not export Java_app_bulb_Motion_${symbol}" >&2
      exit 1
    }
  done
}

expect_library "$1" 183
expect_library "$2" 62
echo "JNI bridge OK for arm64-v8a and x86_64"
