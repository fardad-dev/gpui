#!/usr/bin/env bash
# Builds the Android example, installs it on a running emulator, checks that it
# stays up, and runs the crate's unit tests on the emulator. Run it from the
# repository root with the emulator already booted.
#
# Environment:
#   ANDROID_SERIAL  the emulator's serial, such as emulator-5554 (required). It
#                   must be an emulator, so no physical device is ever used.
#   ANDROID_ABI     arm64-v8a (default) or x86_64: the ABI of the emulator's image.
#   ANDROID_HOME, ANDROID_NDK_HOME  read by build-apk.sh and cargo-ndk.
set -euo pipefail

workspace="$(pwd -P)"
diagnostics="$workspace/target/ci-android"
mkdir -p "$diagnostics"
exec > >(tee "$diagnostics/smoke.log") 2>&1

fail() {
    echo "error: $*" >&2
    exit 1
}

serial="${ANDROID_SERIAL:?set ANDROID_SERIAL to the serial of a running emulator, such as emulator-5554}"
case "$serial" in
    emulator-[0-9]*) ;;
    *) fail "ANDROID_SERIAL must name an emulator (emulator-N), not $serial" ;;
esac
abi="${ANDROID_ABI:-arm64-v8a}"
case "$abi" in
    arm64-v8a) triple=aarch64-linux-android ;;
    x86_64) triple=x86_64-linux-android ;;
    *) fail "ANDROID_ABI must be arm64-v8a or x86_64, not $abi" ;;
esac

example_directory="$workspace/crates/gpui_platform_android/examples/android"
target_dir="${CARGO_TARGET_DIR:-"$workspace/target"}"
if [[ "$target_dir" != /* ]]; then
    target_dir="$workspace/$target_dir"
fi
package=dev.zed.gpui.android_example
activity=dev.zed.gpui.GpuiActivity
scratch="$(mktemp -d "${TMPDIR:-/tmp}/gpui-android-smoke.XXXXXXXX")"

cleanup() {
    local status=$?
    trap - EXIT
    if (( status != 0 )); then
        adb -s "$serial" logcat -d > "$diagnostics/logcat.txt" 2>&1 || true
    fi
    rm -rf "$scratch"
    exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

adb_device() {
    adb -s "$serial" "$@"
}

[[ "$(adb -s "$serial" get-state 2>/dev/null || true)" == device ]] \
    || fail "$serial is not connected"
[[ "$(adb_device shell getprop sys.boot_completed | tr -d '\r')" == 1 ]] \
    || fail "$serial has not finished booting"
device_abi="$(adb_device shell getprop ro.product.cpu.abi | tr -d '\r')"
[[ "$device_abi" == "$abi" ]] \
    || fail "$serial runs $device_abi, but ANDROID_ABI is $abi"

# Release: the emulator's Vulkan driver crashes on the debug object names wgpu sets in debug builds.
ANDROID_ABI="$abi" bash "$example_directory/build-apk.sh" --release --locked
apk="$target_dir/gpui-android-example/GPUIAndroidExample.apk"

install_log="$(adb_device install -r "$apk" 2>&1 || true)"
echo "$install_log"
grep -Fq Success <<< "$install_log" || fail "installing $apk on $serial failed"

# A locked screen would hide the activity from the screenshot.
adb_device shell input keyevent KEYCODE_WAKEUP > /dev/null 2>&1 || true
adb_device shell wm dismiss-keyguard > /dev/null 2>&1 || true
launch_log="$(adb_device shell am start -W -n "$package/$activity" 2>&1 | tr -d '\r' || true)"
echo "$launch_log"
grep -Fq 'Status: ok' <<< "$launch_log" || fail "$package/$activity did not start"

app_pid() {
    adb_device shell pidof "$package" 2>/dev/null | tr -d '\r' || true
}
pid="$(app_pid)"
[[ -n "$pid" ]] || fail "$package is not running after the launch"
sleep 5
[[ "$(app_pid)" == "$pid" ]] || fail "$package stopped or restarted within 5 s of the launch (pid $pid)"
echo "$package is still running as pid $pid after 5 s"

if ! adb_device exec-out screencap -p > "$diagnostics/example.png"; then
    rm -f "$diagnostics/example.png"
    echo 'Could not capture screenshot' >&2
fi

# cargo-ndk is the only path that links the test binaries, because a plain cargo
# with the environment from `cargo ndk-env` fails to link them. cargo-ndk
# renders cargo's messages itself, so the binaries are named by a second cargo
# run with the same environment. That run finds the artifacts fresh and only
# prints them in JSON.
cargo ndk -t "$abi" -P 26 test -p gpui_platform_android --no-run --locked
cargo ndk-env -t "$abi" -P 26 > "$scratch/ndk-env.sh"
# shellcheck source=/dev/null
source "$scratch/ndk-env.sh"
cargo test -p gpui_platform_android --target "$triple" --no-run --locked \
    --message-format=json > "$scratch/test-build.json"
jq -Rr 'fromjson? | select(.reason == "compiler-artifact" and .profile.test and .executable != null) | .executable' \
    "$scratch/test-build.json" > "$scratch/test-binaries"
[[ -s "$scratch/test-binaries" ]] || fail 'cargo built no test binaries for gpui_platform_android'

: > "$diagnostics/tests.log"
status=0
while IFS= read -r binary; do
    echo "== $(basename "$binary")" | tee -a "$diagnostics/tests.log"
    if ! ANDROID_SERIAL="$serial" sh "$example_directory/test-runner.sh" "$binary" 2>&1 \
        | tee -a "$diagnostics/tests.log"; then
        status=1
    fi
done < "$scratch/test-binaries"
(( status == 0 )) || fail 'unit tests failed on the emulator'

echo 'Android emulator smoke test passed'
