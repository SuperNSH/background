#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

udid=${SIM_UDID:-$(xcrun simctl list devices available -j | python3 -I -c '
import json, sys
devices = json.load(sys.stdin)["devices"]
print(next(d["udid"] for runtime, items in sorted(devices.items(), reverse=True) if "iOS" in runtime for d in items if "iPhone" in d["name"]))')}
xcrun simctl bootstatus "$udid" -b

binaries=$(cargo test -p nsh-background --all-features --target aarch64-apple-ios-sim --no-run --message-format=json \
  | jq -r 'select(.reason == "compiler-artifact" and .executable != null and .profile.test) | .executable')
for binary in $binaries; do
  xcrun simctl spawn "$udid" "$binary"
done
