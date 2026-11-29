#!/bin/sh
set -eu
case "${1:-}" in
  login|mcp-login) ;;
  *) exit 2 ;;
esac
printf '\033[1mOpen https://login.example.test/device and enter code ABCD-1234\033[0m\n'
printf 'Paste code here: '
read -r code
if [ "$code" != "good-code" ]; then
  printf 'invalid code\n' >&2
  exit 1
fi
mkdir -p "$CLI_CONFIG"
printf '{"signed":true}' > "$CLI_CONFIG/creds.json"
printf 'Signed in\n'
