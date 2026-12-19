//! Task dispatch for the Android platform.
//!
//! Foreground tasks run on the thread that owns the activity's `ALooper`. Each
//! queued foreground task wakes that looper, so the main loop calls
//! [`AndroidDispatcher::flush_main_thread_tasks`] instead of waiting for an
//! unrelated event. Background tasks run on a pool of worker threads, and
//! delayed tasks wait on a timer thread until they are due.
//!
//! The wake is a plain `ALooper_wake` and the dispatcher adds no source to the
//! looper. The activity's poll loop logs events from sources it does not own.

use std::{
    collections::BTreeMap,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use gpui::{
    PlatformDispatcher, Priority, PriorityQueueReceiver, PriorityQueueSender, RunnableVariant,
    ThreadPriority, profiler,
};
use ndk::looper::{ForeignLooper, ThreadLooper};
use parking_lot::{Condvar, Mutex};

/// A task as it sits in a queue.
type Task = Box<dyn FnOnce() + Send + 'static>;

/// The background pool never has fewer workers than this.
const MIN_THREADS: usize = 2;

/// GPUI dispatcher for Android.
///
/// Create it on the thread that owns the activity's looper. Foreground tasks
/// run on that thread, background tasks run on the worker pool, and delayed
/// tasks run on the timer thread once they are due.
pub struct AndroidDispatcher {
    main_thread_id: thread::ThreadId,
    /// The main thread's looper. `None` for the headless dispatcher, which has
    /// no activity to wake.
    looper: Option<ForeignLooper>,
    main_sender: PriorityQueueSender<Task>,
    /// The dispatcher keeps a receiver alive so the queue stays open. Only
    /// [`AndroidDispatcher::flush_main_thread_tasks`] pops from it.
    main_receiver: Mutex<PriorityQueueReceiver<Task>>,
    background_sender: PriorityQueueSender<Task>,
    timers: Arc<Timers>,
}

impl AndroidDispatcher {
    /// Creates a dispatcher on the calling thread, which must be the Android
    /// main thread.
    ///
    /// # Panics
    ///
    /// Panics if the calling thread has no `ALooper`.
    pub fn new() -> Self {
        let looper = ThreadLooper::for_thread()
            .expect("AndroidDispatcher::new() must be called on the Android main thread");
        Self::with_looper(Some(looper.as_foreign().clone()))
    }

    /// Creates a dispatcher without a looper, for tests. Its main-thread tasks
    /// run when the test calls [`Self::flush_main_thread_tasks`].
    #[cfg(test)]
    fn new_headless() -> Self {
        Self::with_looper(None)
    }

    fn with_looper(looper: Option<ForeignLooper>) -> Self {
        let (main_sender, main_receiver) = PriorityQueueReceiver::<Task>::new();
        let (background_sender, background_receiver) = PriorityQueueReceiver::<Task>::new();

        let thread_count = thread::available_parallelism()
            .map_or(MIN_THREADS, |count| count.get().max(MIN_THREADS));
        for index in 0..thread_count {
            let receiver = background_receiver.clone();
            thread::Builder::new()
                .name(format!("Worker-{index}"))
                .spawn(move || {
                    for task in receiver.iter() {
                        task();
                    }
                })
                .expect("failed to spawn a background worker");
        }

        let timers = Arc::new(Timers::default());
        let timer_thread = Arc::clone(&timers);
        thread::Builder::new()
            .name("Timer".to_owned())
            .spawn(move || timer_thread.run())
            .expect("failed to spawn the timer thread");

        Self {
            main_thread_id: thread::current().id(),
            looper,
            main_sender,
            main_receiver: Mutex::new(main_receiver),
            background_sender,
            timers,
        }
    }

    /// Runs the queued main-thread tasks, including tasks that they queue.
    ///
    /// The activity's main loop calls this each time its looper wakes.
    pub fn flush_main_thread_tasks(&self) {
        loop {
            // The lock is released before the task runs, so the task can queue more work.
            let next = self.main_receiver.lock().try_pop();
            let Ok(Some(task)) = next else { break };
            task();
        }
    }

    /// Queues a main-thread task and wakes the looper. The wake also happens
    /// when called on the main thread: a task queued while input or drawing is
    /// in progress must not wait for an unrelated wakeup.
    fn queue_main(&self, priority: Priority, task: Task) {
        enqueue(&self.main_sender, priority, task);
        if let Some(looper) = &self.looper {
            looper.wake();
        }
    }

    fn queue_background(&self, priority: Priority, task: Task) {
        enqueue(&self.background_sender, priority, task);
    }

    fn queue_after(&self, delay: Duration, task: Task) {
        self.timers.push(Instant::now() + delay, task);
    }
}

/// Queues `task`. The queue only closes when all of its receivers are gone,
/// and the dispatcher keeps its receivers alive, so a failed send is not
/// expected. If it happens, the task is forgotten rather than dropped: it may
/// wrap a future that is not `Send`, and dropping that here is unsound.
fn enqueue(sender: &PriorityQueueSender<Task>, priority: Priority, task: Task) {
    if let Err(error) = sender.send(priority, task) {
        std::mem::forget(error);
    }
}

/// Wraps a runnable as a queued task, recording it with the profiler as the
/// other backends do.
fn run_task(runnable: RunnableVariant) -> Task {
    Box::new(move || {
        let location = runnable.metadata().location;
        let spawned = runnable.metadata().spawned;
        profiler::update_running_task(spawned, location);
        runnable.run();
        profiler::save_task_timing();
    })
}

impl PlatformDispatcher for AndroidDispatcher {
    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.main_thread_id
    }

    fn dispatch(&self, runnable: RunnableVariant, priority: Priority) {
        self.queue_background(priority, run_task(runnable));
    }

    fn dispatch_on_main_thread(&self, runnable: RunnableVariant, priority: Priority) {
        self.queue_main(priority, run_task(runnable));
    }

    fn dispatch_after(&self, duration: Duration, runnable: RunnableVariant) {
        self.queue_after(duration, run_task(runnable));
    }

    fn spawn_dedicated_thread(
        &self,
        name: String,
        _priority: ThreadPriority,
        body: Box<dyn FnOnce() + Send>,
    ) -> anyhow::Result<()> {
        // Thread priorities are not applied on Android yet.
        thread::Builder::new().name(name).spawn(body)?;
        Ok(())
    }
}

/// Delayed tasks ordered by due time. Tasks due at the same instant run in the
/// order they were queued.
#[derive(Default)]
struct Timers {
    state: Mutex<TimerState>,
    changed: Condvar,
}

#[derive(Default)]
struct TimerState {
    pending: BTreeMap<(Instant, u64), Task>,
    next_seq: u64,
}

impl Timers {
    fn push(&self, due: Instant, task: Task) {
        {
            let mut state = self.state.lock();
            let seq = state.next_seq;
            state.next_seq += 1;
            state.pending.insert((due, seq), task);
        }
        self.changed.notify_one();
    }

    /// Runs on the timer thread. Waits for the earliest task, runs it, and
    /// repeats.
    fn run(&self) {
        let mut state = self.state.lock();
        loop {
            let next_due = state.pending.first_key_value().map(|((due, _), _)| *due);
            let Some(due) = next_due else {
                self.changed.wait(&mut state);
                continue;
            };
            if due > Instant::now() {
                self.changed.wait_until(&mut state, due);
                continue;
            }
            let Some((_, task)) = state.pending.pop_first() else {
                continue;
            };
            // The lock is released before the task runs, so the task can queue timers.
            drop(state);
            task();
            state = self.state.lock();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// Bounds every wait in these tests, so a broken dispatcher fails instead of hanging.
    const TEST_TIMEOUT: Duration = Duration::from_secs(10);

    /// Background workers run the queued tasks.
    #[test]
    fn background_tasks_run() {
        let dispatcher = AndroidDispatcher::new_headless();
        let (sender, receiver) = mpsc::channel::<()>();

        for _ in 0..10 {
            let sender = sender.clone();
            dispatcher
                .queue_background(Priority::Medium, Box::new(move || sender.send(()).unwrap()));
        }

        for _ in 0..10 {
            receiver
                .recv_timeout(TEST_TIMEOUT)
                .expect("a background task ran");
        }
    }

    /// A delayed task runs only after its delay has passed.
    #[test]
    fn delayed_tasks_not_early() {
        let dispatcher = AndroidDispatcher::new_headless();
        let delay = Duration::from_millis(20);
        let (sender, receiver) = mpsc::channel::<Instant>();

        let queued_at = Instant::now();
        dispatcher.queue_after(
            delay,
            Box::new(move || sender.send(Instant::now()).unwrap()),
        );

        let ran_at = receiver
            .recv_timeout(TEST_TIMEOUT)
            .expect("the delayed task ran");
        assert!(
            ran_at.duration_since(queued_at) >= delay,
            "the task ran before its delay"
        );
    }

    /// Main-thread tasks wait for the flush, and a task queued during the flush runs in the same flush.
    #[test]
    fn main_thread_tasks_run_on_flush() {
        let dispatcher = Arc::new(AndroidDispatcher::new_headless());
        let order = Arc::new(Mutex::new(Vec::new()));

        let first = Arc::clone(&order);
        let inner_dispatcher = Arc::clone(&dispatcher);
        dispatcher.queue_main(
            Priority::Medium,
            Box::new(move || {
                first.lock().push(1);
                let nested = Arc::clone(&first);
                inner_dispatcher
                    .queue_main(Priority::Medium, Box::new(move || nested.lock().push(3)));
            }),
        );
        let second = Arc::clone(&order);
        dispatcher.queue_main(Priority::Medium, Box::new(move || second.lock().push(2)));

        assert!(order.lock().is_empty(), "nothing runs before the flush");
        dispatcher.flush_main_thread_tasks();
        assert_eq!(*order.lock(), vec![1, 2, 3]);
    }
}
