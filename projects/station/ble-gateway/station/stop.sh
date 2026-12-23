#!/bin/sh
for p in $(pidof ble-gateway 2>/dev/null); do
    kill "$p" 2>/dev/null || true
done
sleep 1
for p in $(pidof ble-gateway 2>/dev/null); do
    kill -9 "$p" 2>/dev/null || true
done
exit 0
