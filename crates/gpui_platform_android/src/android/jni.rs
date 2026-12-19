//! JNI access to the activity.
//!
//! The helpers attach the calling thread to the JVM and give the closure the
//! environment and the activity. A call that fails leaves its Java exception
//! pending, so the helpers describe it to logcat and clear it before the error
//! is returned.

use super::application;
use anyhow::{Context as _, Result};
use jni::{
    Env, JavaVM, jni_sig, jni_str,
    objects::{JObject, JString, JValue},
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

/// The character that a key produces with `meta_state`, from
/// `KeyEvent.getUnicodeChar`. Zero when the key produces none or the call
/// fails. `action` is the `AKEY_EVENT_ACTION_*` of the event.
pub(super) fn key_unicode_char(key_code: i32, action: i32, meta_state: i32) -> u32 {
    let produced = with_activity(|env, _activity| {
        let event = env.new_object(
            jni_str!("android/view/KeyEvent"),
            jni_sig!("(II)V"),
            &[JValue::Int(action), JValue::Int(key_code)],
        )?;
        env.call_method(
            &event,
            jni_str!("getUnicodeChar"),
            jni_sig!("(I)I"),
            &[JValue::Int(meta_state)],
        )?
        .i()
    });
    match produced {
        Ok(character) => u32::try_from(character).unwrap_or(0),
        Err(error) => {
            log::debug!("no unicode character for key {key_code}: {error:#}");
            0
        }
    }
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
