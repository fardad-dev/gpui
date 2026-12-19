#!/usr/bin/env bash
#
# Builds the Android example into a signed APK without Gradle.
#
# Requirements:
#   - Rust with the target: rustup target add aarch64-linux-android
#   - cargo-ndk (cargo install cargo-ndk) and the Android NDK. cargo-ndk finds the
#     NDK under $ANDROID_HOME/ndk, or uses ANDROID_NDK_HOME when it is set.
#   - Android SDK build-tools (aapt2, zipalign, apksigner). The newest version
#     under $ANDROID_HOME/build-tools is used.
#   - The platform android.jar for ANDROID_PLATFORM (default android-35).
#   - A JDK on PATH for keytool (creates the debug keystore on the first run) and
#     for apksigner.
#   - ANDROID_HOME (also read as ANDROID_SDK_ROOT) defaults to
#     $HOME/Library/Android/sdk on macOS and $HOME/Android/Sdk elsewhere.
#
# Usage:
#   crates/gpui_platform_android/examples/android/build-apk.sh [CARGO_ARGS...]
#
# Extra arguments are passed to `cargo ndk build`, for example --release.
# The APK is written to <target>/gpui-android-example/GPUIAndroidExample.apk,
# where <target> is CARGO_TARGET_DIR or the repository's target directory.

set -euo pipefail

fail() {
    echo "error: $*" >&2
    exit 1
}

repository_root="$(git rev-parse --show-toplevel)"
example_directory="$repository_root/crates/gpui_platform_android/examples/android"
target_directory="${CARGO_TARGET_DIR:-"$repository_root/target"}"
if [[ "$target_directory" != /* ]]; then
    target_directory="$repository_root/$target_directory"
fi
output_directory="$target_directory/gpui-android-example"
apk="$output_directory/GPUIAndroidExample.apk"
keystore="$output_directory/debug.keystore"

if [[ "$(uname)" == Darwin ]]; then
    default_android_home="$HOME/Library/Android/sdk"
else
    default_android_home="$HOME/Android/Sdk"
fi
android_home="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$default_android_home}}"
platform="${ANDROID_PLATFORM:-android-35}"

build_tools="$(ls -d "$android_home"/build-tools/* 2>/dev/null | sort -V | tail -n 1 || true)"
[[ -n "$build_tools" ]] || fail "no build-tools under $android_home/build-tools"
aapt2="$build_tools/aapt2"
zipalign="$build_tools/zipalign"
apksigner="$build_tools/apksigner"
for tool in "$aapt2" "$zipalign" "$apksigner"; do
    [[ -x "$tool" ]] || fail "missing $tool"
done

android_jar="$android_home/platforms/$platform/android.jar"
[[ -f "$android_jar" ]] || fail "missing $android_jar (set ANDROID_PLATFORM to an installed platform)"
command -v keytool >/dev/null || fail "keytool is not on PATH; install a JDK"

cd "$repository_root"
mkdir -p "$output_directory"
work_directory="$(mktemp -d "$output_directory/work.XXXXXX")"
trap 'rm -rf "$work_directory"' EXIT

cargo ndk -t arm64-v8a -P 26 build -p gpui_platform_android --example android_example "$@"

# cargo-ndk writes the library under the target triple and the profile, which
# is debug unless the arguments ask for release.
profile=debug
for argument in "$@"; do
    if [[ "$argument" == --release ]]; then
        profile=release
    fi
done
library="$target_directory/aarch64-linux-android/$profile/examples/libandroid_example.so"
[[ -f "$library" ]] || fail "missing $library after the build"

# The library name must match android.app.lib_name in the manifest.
mkdir -p "$work_directory/lib/arm64-v8a"
cp "$library" "$work_directory/lib/arm64-v8a/libandroid_example.so"

"$aapt2" link -o "$work_directory/base.apk" \
    --manifest "$example_directory/AndroidManifest.xml" \
    -I "$android_jar"

# The library is stored uncompressed, so zipalign can page-align it.
(cd "$work_directory" && zip -q -X -0 base.apk lib/arm64-v8a/libandroid_example.so)
"$zipalign" -f -p 4 "$work_directory/base.apk" "$work_directory/aligned.apk"

if [[ ! -f "$keystore" ]]; then
    keytool -genkeypair -keystore "$keystore" -storepass android -keypass android \
        -alias androiddebugkey -keyalg RSA -keysize 2048 -validity 10000 \
        -dname "CN=Android Debug,O=Android,C=US" >/dev/null
fi
"$apksigner" sign --ks "$keystore" --ks-pass pass:android --key-pass pass:android \
    --ks-key-alias androiddebugkey --out "$apk" "$work_directory/aligned.apk"
"$apksigner" verify "$apk"

printf 'Built APK: %s\n' "$apk"
