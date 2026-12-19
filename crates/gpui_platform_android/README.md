# gpui_platform_android

The experimental Android backend for [GPUI](https://gpui.rs). The app runs in a
`NativeActivity`, and [android-activity](https://crates.io/crates/android-activity)
delivers the activity's events. The window is drawn with wgpu on the activity's
surface.

The backend provides:

- The app's main loop, which runs GPUI's main-thread tasks, the activity's
  events and the window's frames.
- One window that fills the activity's surface. wgpu renders with Vulkan or
  OpenGL ES.
- The system fonts in `/system/fonts`, such as Roboto and Noto Sans.
- Touch input, hardware keys, and the Back key. Back goes to the app's back
  action when one is set, and to the system otherwise.
- Insets for the system bars, display cutouts and the soft keyboard.
- The clipboard, opening URLs, the system light or dark appearance and displays.

The minimum API level is 26 (Android 8.0).

`dev.zed.gpui.GpuiActivity`, in `java/`, is a small activity that reports the
insets and shows and hides the soft keyboard. It is the only Java code in the
backend.

## Use the backend in an app

Build the app as a `cdylib`, and depend on `gpui_platform`,
`gpui_platform_android`, and `android-activity` with the `native-activity`
feature. Export `android_main`, which calls `init` before it creates the
platform:

```rust
#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
    gpui_platform_android::init(app);
    gpui_platform::application().run(|cx| {
        // Open windows here, as on the other platforms.
    });
}
```

In the app's manifest, name `dev.zed.gpui.GpuiActivity` as the activity, or a
subclass of it, and set `android.app.lib_name` to the library's name. Add
`java/dev/zed/gpui/GpuiActivity.java` to the app's Java sources, as the build
script does for the example. With a plain `NativeActivity` the app runs, but it
gets no insets and no soft keyboard.

## Build and run the example

`examples/android.rs` shows the insets, counts taps and toggles the soft
keyboard. `examples/android/build-apk.sh` builds it into a signed APK without
Gradle. The script needs cargo-ndk, the Android NDK, build-tools 31 or later,
the `android-35` platform and a JDK 11 or later. Its header lists the details.

```sh
rustup target add aarch64-linux-android
crates/gpui_platform_android/examples/android/build-apk.sh
adb install -r target/gpui-android-example/GPUIAndroidExample.apk
adb shell am start -n dev.zed.gpui.android_example/dev.zed.gpui.GpuiActivity
```

Set `ANDROID_ABI=x86_64` to build for an x86_64 emulator image. Use
`adb -s <serial>` when more than one device is connected.

## Run the unit tests

Build the test binary with cargo-ndk. Then, with the NDK environment from
`cargo ndk-env`, ask cargo for the binary's path: it finds the build fresh and
prints it on the `Executable` line. Run the binary through the test runner,
which pushes it to the device and returns its exit status:

```sh
cargo ndk -t arm64-v8a -P 26 test -p gpui_platform_android --no-run
source <(cargo ndk-env -t arm64-v8a -P 26)
cargo test -p gpui_platform_android --target aarch64-linux-android --no-run
crates/gpui_platform_android/examples/android/test-runner.sh <path from the Executable line>
```

Set `ANDROID_SERIAL` to choose a device when more than one is connected.
`.github/scripts/android-emulator-smoke.sh` runs the example and these tests on
an emulator. The daily CI job runs it.

## Not supported yet

- Accessibility: no accessibility tree reaches TalkBack.
- File open and save dialogs.
- Credentials.
- Registering URL schemes at runtime. Declare the scheme in the manifest. The
  app does not receive opened URLs yet.
- More than one window. The activity has one window.
- Text typed with the soft keyboard. The keyboard shows and hides with focus,
  but its text does not reach the app yet.
- Restarting the app, revealing a path, opening a file with another app, and
  keeping the screen awake.
- The keyboard inset on API 26 to 29. The window resizes for the keyboard there,
  so the keyboard reports no inset.

Parts of this backend are adapted from gpui-mobile by Balamurali Pandranki (https://github.com/itsbalamurali/gpui-mobile), used under its Apache-2.0 license option.
