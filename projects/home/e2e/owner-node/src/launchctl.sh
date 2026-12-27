#!/bin/sh
state="$(dirname "$0")/../tmp/launchd"
mkdir -p "$state"
echo "$*" >> "$state/calls"

value() {
  /usr/bin/plutil -extract "$1" raw -o - "$state/job"
}

keep() {
  log="$(value StandardOutPath)"
  while :; do
    env -i HOME="$(cd "$state/../../home" && pwd)" USER=other PATH=/usr/bin:/bin SSH_AUTH_SOCK=/none TMPDIR=/none \
      "$(value ProgramArguments.0)" >> "$log" 2>&1 < /dev/null &
    echo $! > "$state/pid"
    wait $!
    if [ $? -eq 0 ] || [ -e "$state/ending" ]; then
      break
    fi
    sleep 1
  done
  rm -f "$state/keeper"
}

case "$1" in
  enable) ;;
  print) [ -e "$state/job" ] || exit 113 ;;
  bootstrap)
    [ ! -e "$state/refuses" ] || exit 5
    [ ! -e "$state/job" ] || exit 5
    /usr/bin/plutil -lint -s "$3" || exit 5
    cp "$3" "$state/job"
    touch "$state/keeper"
    "$0" keep > /dev/null 2>&1 < /dev/null &
    ;;
  keep) keep ;;
  bootout)
    [ -e "$state/job" ] || exit 3
    touch "$state/ending"
    while [ -e "$state/keeper" ]; do
      kill -TERM "$(cat "$state/pid")" 2> /dev/null
      sleep 0.2
    done
    rm -f "$state/ending" "$state/job" "$state/pid"
    ;;
  *) exit 64 ;;
esac
