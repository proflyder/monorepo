#!/bin/sh
DIR=/data/quasar/ble-gateway
echo "== process =="
pidof ble-gateway 2>/dev/null || echo "not running"
echo "== adapter =="
hciconfig hci0 2>/dev/null | sed -n '1,4p'
echo "== last log =="
tail -20 "$DIR/ble-gateway.log" 2>/dev/null || true
echo "== status =="
cat "$DIR/status" 2>/dev/null || true
