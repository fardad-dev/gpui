//! The application entry point and main loop.
//!
//! `android-activity` calls the app's `android_main` on a thread that owns the
//! activity's looper. [`init`] stores the activity, and [`run`] drives GPUI's
//! main-thread tasks and the activity's events on that thread.

use super::{CallbackSlot, platform::AndroidPlatformState};
use android_activity::{AndroidApp, MainEvent, PollEvent};
use gpui::AppLifecyclePhase;
use std::{cell::Cell, rc::Rc, sync::OnceLock};

/// The app's `AndroidApp`, stored by [`init`].
static ANDROID_APP: OnceLock<AndroidApp> = OnceLock::new();

/// Stores the `AndroidApp` that the Android platform runs on.
///
/// Call this first in `android_main`, before the platform is created:
///
/// ```rust,ignore
/// #[unsafe(no_mangle)]
/// fn android_main(app: android_activity::AndroidApp) {
///     gpui_platform_android::init(app);
///     gpui_platform::application().run(|cx| { /* ... */ });
/// }
/// ```
///
/// The backend supports one activity per process. A second call panics, because
/// the stored app would still be the activity that the system destroyed.
///
/// # Panics
///
/// Panics if called more than once.
pub fn init(app: AndroidApp) {
    if ANDROID_APP.set(app).is_err() {
        panic!(
            "gpui_platform_android::init was called twice; the Android backend supports one activity per process"
        );
    }
}

/// The app stored by [`init`], if it has been called.
pub(super) fn app() -> Option<&'static AndroidApp> {
    ANDROID_APP.get()
}

/// Lifecycle state of the application. Its callbacks run on the main thread.
#[derive(Default)]
pub(super) struct AndroidApplicationState {
    running: Cell<bool>,
    finish_launching: CallbackSlot<Box<dyn FnOnce()>>,
    pub(super) quit: CallbackSlot<Box<dyn FnMut() -> bool>>,
    pub(super) app_lifecycle: CallbackSlot<Box<dyn FnMut(AppLifecyclePhase)>>,
    pub(super) memory_warning: CallbackSlot<Box<dyn FnMut()>>,
    /// The phase last reported to the app.
    last_phase: Cell<Option<AppLifecyclePhase>>,
    exit_requested: Cell<bool>,
}

impl AndroidApplicationState {
    fn run_launch_callback(&self) {
        if let Some(callback) = self.finish_launching.take() {
            callback();
        }
    }

    fn notify_app_lifecycle(&self, phase: AppLifecyclePhase) {
        // Focus and resume events repeat the phase of the event before them.
        // Report a phase only when it changes.
        if self.last_phase.replace(Some(phase)) == Some(phase) {
            return;
        }
        self.app_lifecycle.with(|callback| callback(phase));
    }

    fn notify_memory_warning(&self) {
        self.memory_warning.with(|callback| callback());
    }

    /// Runs the quit callbacks and ends the main loop. Android cannot veto the
    /// destruction of an activity, so the callbacks' answers are not used.
    fn notify_quit(&self) {
        self.quit.with(|callback| callback());
        self.exit_requested.set(true);
    }
}

/// Runs the main loop until the activity is destroyed.
///
/// The launch callback runs once, before the first wait. Each wake runs the
/// events that the activity delivered and then GPUI's main-thread tasks.
pub(super) fn run(platform: &Rc<AndroidPlatformState>, on_finish_launching: Box<dyn FnOnce()>) {
    assert!(
        !platform.application.running.replace(true),
        "the Android application is already running"
    );
    platform
        .application
        .finish_launching
        .set(on_finish_launching);
    platform.application.run_launch_callback();
    platform.dispatcher.flush_main_thread_tasks();

    while !platform.application.exit_requested.get() {
        platform.app.poll_events(None, |event| match event {
            PollEvent::Main(event) => handle_main_event(platform, event),
            // A wake or a timeout needs only the task flush below.
            _ => {}
        });
        platform.dispatcher.flush_main_thread_tasks();
    }
    log::info!("the Android main loop has exited");
}

/// Handles one activity event. Lifecycle, memory and exit updates go to the
/// foreground executor, so GPUI changes only between events.
fn handle_main_event(platform: &Rc<AndroidPlatformState>, event: MainEvent<'_>) {
    if let Some(phase) = lifecycle_phase(&event) {
        defer(platform, move |state| {
            state.application.notify_app_lifecycle(phase)
        });
    }
    match event {
        MainEvent::LowMemory => defer(platform, |state| state.application.notify_memory_warning()),
        MainEvent::Destroy => defer(platform, |state| state.application.notify_quit()),
        // Lifecycle events were handled above.
        MainEvent::Start
        | MainEvent::Resume { .. }
        | MainEvent::GainedFocus
        | MainEvent::Pause
        | MainEvent::LostFocus
        | MainEvent::Stop => {}
        MainEvent::SaveState { .. } => log::debug!("saving instance state is not supported yet"),
        event => platform.window_event(&event),
    }
}

/// The lifecycle phase that an activity event moves to, if it moves one.
///
/// Focus counts as active and inactive, which matches the table on
/// [`AppLifecyclePhase`]. Destroying the activity disconnects its scene.
fn lifecycle_phase(event: &MainEvent<'_>) -> Option<AppLifecyclePhase> {
    Some(match event {
        MainEvent::Start => AppLifecyclePhase::Foreground,
        MainEvent::Resume { .. } | MainEvent::GainedFocus => AppLifecyclePhase::Active,
        MainEvent::Pause | MainEvent::LostFocus => AppLifecyclePhase::Inactive,
        MainEvent::Stop => AppLifecyclePhase::Background,
        MainEvent::Destroy => AppLifecyclePhase::Disconnected,
        _ => return None,
    })
}

/// Runs `update` on the foreground executor, after the event handler returns.
fn defer(
    platform: &Rc<AndroidPlatformState>,
    update: impl FnOnce(&AndroidPlatformState) + 'static,
) {
    let state = Rc::clone(platform);
    platform
        .foreground_executor
        .spawn(async move { update(&state) })
        .detach();
}

impl AndroidPlatformState {
    /// Window and input events. The window code handles them once it exists;
    /// until then they are only logged.
    fn window_event(&self, event: &MainEvent<'_>) {
        log::debug!("window event not handled yet: {event:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn launch_callback_runs_once_and_can_register_callbacks() {
        let state = Rc::new(AndroidApplicationState::default());
        let launches = Rc::new(Cell::new(0));
        state.finish_launching.set(Box::new({
            let state = Rc::downgrade(&state);
            let launches = launches.clone();
            move || {
                launches.set(launches.get() + 1);
                state.upgrade().unwrap().memory_warning.set(Box::new(|| {}));
            }
        }));
        state.run_launch_callback();
        state.run_launch_callback();
        assert_eq!(launches.get(), 1);
        assert!(state.memory_warning.take().is_some());
    }

    #[test]
    fn lifecycle_callback_replacement_survives_dispatch() {
        let state = Rc::new(AndroidApplicationState::default());
        let events = Rc::new(RefCell::new(Vec::new()));
        state.app_lifecycle.set(Box::new({
            let state = Rc::downgrade(&state);
            let events = events.clone();
            move |phase| {
                events.borrow_mut().push((0, phase));
                state.upgrade().unwrap().app_lifecycle.set(Box::new({
                    let events = events.clone();
                    move |phase| events.borrow_mut().push((1, phase))
                }));
            }
        }));
        state.notify_app_lifecycle(AppLifecyclePhase::Foreground);
        state.notify_app_lifecycle(AppLifecyclePhase::Inactive);
        assert_eq!(
            *events.borrow(),
            [
                (0, AppLifecyclePhase::Foreground),
                (1, AppLifecyclePhase::Inactive)
            ]
        );
    }

    #[test]
    fn memory_warning_callback_is_restored_after_dispatch() {
        let state = Rc::new(AndroidApplicationState::default());
        let warnings = Rc::new(Cell::new(0));
        state.memory_warning.set(Box::new({
            let state = Rc::downgrade(&state);
            let warnings = warnings.clone();
            move || {
                warnings.set(warnings.get() + 1);
                state.upgrade().unwrap().quit.set(Box::new(|| true));
            }
        }));
        state.notify_memory_warning();
        state.notify_memory_warning();
        assert_eq!(warnings.get(), 2);
        assert!(state.quit.take().is_some());
    }

    #[test]
    fn lifecycle_removal_survives_reentrant_dispatch() {
        let state = Rc::new(AndroidApplicationState::default());
        let events = Rc::new(RefCell::new(Vec::new()));
        state.app_lifecycle.set(Box::new({
            let state = Rc::downgrade(&state);
            let events = events.clone();
            move |phase| {
                events.borrow_mut().push(phase);
                let state = state.upgrade().unwrap();
                state.app_lifecycle.take();
                state.notify_app_lifecycle(AppLifecyclePhase::Inactive);
            }
        }));
        state.notify_app_lifecycle(AppLifecyclePhase::Disconnected);
        state.notify_app_lifecycle(AppLifecyclePhase::Foreground);
        assert_eq!(*events.borrow(), [AppLifecyclePhase::Disconnected]);
    }

    #[test]
    fn repeated_phases_are_reported_once() {
        let state = AndroidApplicationState::default();
        let events = Rc::new(RefCell::new(Vec::new()));
        state.app_lifecycle.set(Box::new({
            let events = events.clone();
            move |phase| events.borrow_mut().push(phase)
        }));
        state.notify_app_lifecycle(AppLifecyclePhase::Active);
        state.notify_app_lifecycle(AppLifecyclePhase::Active);
        state.notify_app_lifecycle(AppLifecyclePhase::Inactive);
        state.notify_app_lifecycle(AppLifecyclePhase::Active);
        assert_eq!(
            *events.borrow(),
            [
                AppLifecyclePhase::Active,
                AppLifecyclePhase::Inactive,
                AppLifecyclePhase::Active
            ]
        );
    }

    #[test]
    fn activity_events_map_to_lifecycle_phases() {
        assert_eq!(
            lifecycle_phase(&MainEvent::Start),
            Some(AppLifecyclePhase::Foreground)
        );
        assert_eq!(
            lifecycle_phase(&MainEvent::GainedFocus),
            Some(AppLifecyclePhase::Active)
        );
        assert_eq!(
            lifecycle_phase(&MainEvent::LostFocus),
            Some(AppLifecyclePhase::Inactive)
        );
        assert_eq!(
            lifecycle_phase(&MainEvent::Pause),
            Some(AppLifecyclePhase::Inactive)
        );
        assert_eq!(
            lifecycle_phase(&MainEvent::Stop),
            Some(AppLifecyclePhase::Background)
        );
        assert_eq!(
            lifecycle_phase(&MainEvent::Destroy),
            Some(AppLifecyclePhase::Disconnected)
        );
        assert_eq!(lifecycle_phase(&MainEvent::LowMemory), None);
    }

    #[test]
    fn quit_callbacks_run_and_end_the_loop() {
        let state = AndroidApplicationState::default();
        let quits = Rc::new(Cell::new(0));
        state.quit.set(Box::new({
            let quits = quits.clone();
            move || {
                quits.set(quits.get() + 1);
                false
            }
        }));
        state.notify_quit();
        assert_eq!(quits.get(), 1);
        assert!(state.exit_requested.get());
    }

    #[test]
    fn application_callbacks_are_not_shared_between_states() {
        let first = AndroidApplicationState::default();
        let second = AndroidApplicationState::default();
        let warnings = Rc::new(Cell::new(0));
        first.memory_warning.set(Box::new({
            let warnings = warnings.clone();
            move || warnings.set(warnings.get() + 1)
        }));
        second.notify_memory_warning();
        assert_eq!(warnings.get(), 0);
        first.notify_memory_warning();
        assert_eq!(warnings.get(), 1);
    }
}
