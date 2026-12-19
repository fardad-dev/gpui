//! JNI access to the activity.
//!
//! The helpers attach the calling thread to the JVM and give the closure the
//! environment and the activity. A call that fails leaves its Java exception
//! pending, so the helpers describe it to logcat and clear it before the error
//! is returned.

use super::application;
use anyhow::{Context as _, Result};
use jni::{
    Env, JavaVM,
    objects::{JObject, JString},
};

/// Runs `f` on the calling thread with an attached JNI environment and the
/// activity object.
///
/// # Errors
///
/// Fails if [`super::init`] has not been called, or if `f` returns a JNI error.
pub(super) fn with_activity<T>(
    f: impl FnOnce(&mut Env<'_>, &JObject<'_>) -> jni::errors::Result<T>,
) -> Result<T> {
    let app = application::app().context("the Android app has not been initialized")?;
    // SAFETY: the pointer is the process's JavaVM, which lives as long as the process.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| {
        // SAFETY: the pointer is the activity's global reference, which
        // android-activity keeps alive while the activity exists. `JObject`
        // does not delete the reference when it is dropped.
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        f(env, &activity).map_err(|error| {
            clear_exception(env);
            anyhow::Error::new(error)
        })
    })
}

/// Copies a Java string into a Rust string.
pub(super) fn java_string(env: &mut Env<'_>, value: JObject<'_>) -> jni::errors::Result<String> {
    let string = env.cast_local::<JString>(value)?;
    Ok(String::from(string.mutf8_chars(env)?))
}

/// Describes a pending Java exception to logcat and clears it.
fn clear_exception(env: &mut Env<'_>) {
    if env.exception_check() {
        log::error!("a Java call threw an exception; its stack trace is in logcat");
        env.exception_describe();
        env.exception_clear();
    }
}
