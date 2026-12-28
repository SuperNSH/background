#!/usr/bin/env bash
set -euo pipefail
apk=$1
app=dev.supernsh.background.e2e

fail() {
  echo "::error::$1"
  adb logcat -d -s nsh | tail -n 60
  exit 1
}

seen() {
  local pattern=$1 seconds=$2
  for _ in $(seq "$seconds"); do
    if adb logcat -d -s nsh | grep -E -m1 -- "$pattern"; then return 0; fi
    sleep 1
  done
  fail "no log line matched: $pattern"
}

foreground() {
  local services
  services=$(adb shell dumpsys activity services "$app")
  grep -q "isForeground=true" <<< "$services"
}

alive() {
  [ -n "$(adb shell pidof "$app" || true)" ]
}

# why: with the screen off or locked HOME does nothing, so the app stays on top and am kill spares it.
unlock() {
  adb shell input keyevent KEYCODE_WAKEUP
  adb shell wm dismiss-keyguard > /dev/null
}

adb install -r "$apk"
trap 'adb uninstall "$app" > /dev/null 2>&1 || true' EXIT
adb logcat -c
unlock
adb shell monkey -p "$app" -c android.intent.category.LAUNCHER 1 > /dev/null

echo "== the app queues work and starts a foreground service"
seen 'E2E later Ok' 120
seen 'E2E foreground Ok' 30
foreground || fail "the foreground service is not in the foreground"

echo "== forceAlarmManager sets an alarm"
seen 'E2E alarm Ok' 5
alarms=$(adb shell dumpsys alarm)
grep -q "AlarmBridge" <<< "$alarms" || fail "no alarm was set"

echo "== JobScheduler runs work with constraints"
seen 'E2E ran now' 240

echo "== the foreground service stops"
seen 'E2E ran quiet' 60
seen 'E2E stop Ok' 5
for _ in $(seq 20); do
  foreground || break
  sleep 1
done
if foreground; then fail "the foreground service did not stop"; fi

echo "== a killed app is started again for its work"
for _ in $(seq 20); do
  unlock
  adb shell input keyevent KEYCODE_HOME
  sleep 2
  adb shell am kill "$app"
  alive || break
done
if alive; then
  adb shell dumpsys power | grep mWakefulness= || true
  adb shell dumpsys window | grep -E "mCurrentFocus|isKeyguardShowing|mDreamingLockscreen" || true
  adb shell dumpsys activity processes "$app" | grep -E "ProcessRecord|adj|ProcState" || true
  fail "the app was not killed"
fi
if adb logcat -d -s nsh | grep -q 'E2E ran later'; then fail "the work ran before the app was killed"; fi
adb logcat -c
seen 'E2E headless setup' 300
seen 'E2E ran later' 120
