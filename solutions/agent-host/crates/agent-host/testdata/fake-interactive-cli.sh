#!/bin/sh
set -eu
printf 'cwd=%s\n' "$(pwd)"
for arg in "$@"; do
  printf 'arg=%s\n' "$arg"
done
env | sort | sed 's/^/env:/'
