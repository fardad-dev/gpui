//! Native Android smoke application for GPUI.
//!
//! The activity is `dev.zed.gpui.GpuiActivity`, whose natives report the
//! insets and show the soft keyboard. It calls `android_main`, which hands its
//! app to the Android platform and then runs the same application entry point
//! as desktop GPUI apps. `examples/android/build-apk.sh` packages it.

#[cfg(target_os = "android")]
use gpui::{Context, Window, WindowOptions, div, prelude::*, px, rgb};

#[cfg(target_os = "android")]
struct AndroidExample {
    tap_count: usize,
    keyboard_shown: bool,
}

#[cfg(target_os = "android")]
impl Render for AndroidExample {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let insets = window.insets();
        let safe = insets.safe_area;
        let insets_text = format!(
            "safe area {:.0}/{:.0}/{:.0}/{:.0}, keyboard {:.0}",
            f32::from(safe.top),
            f32::from(safe.right),
            f32::from(safe.bottom),
            f32::from(safe.left),
            f32::from(insets.ime.bottom),
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_start()
            .gap_6()
            .pt(safe.top + px(48.))
            .pr(safe.right)
            .pb(safe.bottom)
            .pl(safe.left)
            .bg(rgb(0x101622))
            .text_color(rgb(0xf5f7ff))
            .child(div().text_3xl().child("GPUI on Android"))
            .child(div().id("insets").child(insets_text))
            .child(
                div()
                    .id("tap-counter")
                    .px_6()
                    .py_3()
                    .rounded_lg()
                    .bg(rgb(0x246bfd))
                    .text_xl()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tap_count += 1;
                        cx.notify();
                    }))
                    .child(format!("Taps: {}", self.tap_count)),
            )
            .child(
                div()
                    .id("keyboard-toggle")
                    .px_6()
                    .py_3()
                    .rounded_lg()
                    .bg(rgb(0x246bfd))
                    .text_xl()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.keyboard_shown = !this.keyboard_shown;
                        if this.keyboard_shown {
                            window.request_virtual_keyboard();
                        } else {
                            window.dismiss_virtual_keyboard();
                        }
                        cx.notify();
                    }))
                    .child("Keyboard"),
            )
            .child(
                div()
                    .max_w(px(320.))
                    .text_center()
                    .child("Rust app in GpuiActivity, GPUI rendering"),
            )
    }
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("gpui_android_example"),
    );
    gpui_platform_android::init(app);
    gpui_platform::application().run(|cx| {
        cx.open_window(WindowOptions::default(), |_, cx| {
            cx.new(|_| AndroidExample {
                tap_count: 0,
                keyboard_shown: false,
            })
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

// The example is a cdylib, so no runner calls `main` on other targets.
#[cfg(not(target_os = "android"))]
#[allow(dead_code)]
fn main() {
    eprintln!("Build this example for an Android target with examples/android/build-apk.sh.");
}
