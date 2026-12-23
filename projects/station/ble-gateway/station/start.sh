#!/bin/sh
DIR=/data/quasar/ble-gateway
BIN="$DIR/ble-gateway"

[ -x "$BIN" ] || exit 1
chmod 700 "$DIR" 2>/dev/null || true

if pidof ble-gateway >/dev/null 2>&1; then
    exit 0
fi

nohup "$BIN" --auto=true --log "$DIR/ble-gateway.log" >>"$DIR/ble-gateway.out" 2>&1 &
exit 0
