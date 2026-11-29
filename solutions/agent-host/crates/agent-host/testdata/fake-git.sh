#!/bin/sh
set -eu
log="$(dirname "$0")/git.log"
printf 'argv:%s\n' "$*" >> "$log"
env | sed 's/^/env:/' >> "$log"
case "$*" in
  *" fetch "*)
    printf 'fatal: could not read from remote with %s\n' "${AGENT_HOST_ASKPASS_TOKEN:-none}" >&2
    exit 128
    ;;
esac
exit 0
