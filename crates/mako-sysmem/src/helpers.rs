use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

/// Threads that help the calling thread through a list of numbered jobs.
///
/// [`Helpers::run`] works through the jobs on the calling thread. Helpers that wake up
/// in time take jobs too, but the caller never waits for a helper that has not started:
/// once every job is taken it only waits for jobs already running. A late or busy
/// machine therefore costs at most what doing all the work alone would.
pub struct Helpers {
    shared: Arc<Shared>,
    caller: Mutex<()>,
    threads: usize,
}

#[derive(Clone, Copy)]
struct Task {
    body: *const (),
    call: unsafe fn(*const (), usize),
    count: usize,
}

// SAFETY: a Task points at a closure that is `Sync`, and helpers only use it while it is
// published and counted in `busy`; `Helpers::run` withdraws it and waits for `busy` to
// reach zero before the closure goes out of scope.
unsafe impl Send for Task {}

struct State {
    task: Option<Task>,
    serial: u64,
    busy: usize,
    panic: Option<Box<dyn Any + Send>>,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    idle: Condvar,
    next: AtomicUsize,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn work(&self, task: Task) {
        loop {
            let index = self.next.fetch_add(1, Ordering::Relaxed);
            if index >= task.count {
                return;
            }
            // SAFETY: see `Task`; the closure behind `body` is alive while the task is in use.
            unsafe { (task.call)(task.body, index) };
        }
    }
}

struct Withdraw<'a>(&'a Shared);

impl Drop for Withdraw<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.task = None;
        while state.busy > 0 {
            state = self
                .0
                .idle
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl Helpers {
    pub fn new(name: &str, threads: usize) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                task: None,
                serial: 0,
                busy: 0,
                panic: None,
            }),
            wake: Condvar::new(),
            idle: Condvar::new(),
            next: AtomicUsize::new(0),
        });
        let mut started = 0;
        for index in 0..threads {
            let worker = Arc::clone(&shared);
            let spawned = std::thread::Builder::new()
                .name(format!("{name}-{index}"))
                .spawn(move || help(&worker));
            match spawned {
                Ok(_) => started += 1,
                Err(error) => log::warn!("cannot start a {name} thread: {error}"),
            }
        }
        Self {
            shared,
            caller: Mutex::new(()),
            threads: started,
        }
    }

    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Calls `job` once for every index below `count`, on this thread and on any helper
    /// that is free. Returns when every call has finished.
    pub fn run<F: Fn(usize) + Sync>(&self, count: usize, job: &F) {
        unsafe fn call<F: Fn(usize)>(body: *const (), index: usize) {
            // SAFETY: `body` was made from a `&F` in `run`, which outlives every call.
            let job = unsafe { &*body.cast::<F>() };
            job(index);
        }
        let caller = match self.caller.try_lock() {
            Ok(caller) => caller,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                (0..count).for_each(job);
                return;
            }
        };
        if self.threads == 0 || count <= 1 {
            (0..count).for_each(job);
            return;
        }
        let shared = &*self.shared;
        let task = Task {
            body: std::ptr::from_ref(job).cast(),
            call: call::<F>,
            count,
        };
        shared.next.store(0, Ordering::Relaxed);
        {
            let mut state = shared.state();
            state.task = Some(task);
            state.serial = state.serial.wrapping_add(1);
            state.panic = None;
        }
        let withdraw = Withdraw(shared);
        shared.wake.notify_all();
        shared.work(task);
        drop(withdraw);
        let panic = shared.state().panic.take();
        drop(caller);
        if let Some(panic) = panic {
            resume_unwind(panic);
        }
    }
}

fn help(shared: &Shared) {
    let mut seen = 0;
    loop {
        let task = {
            let mut state = shared.state();
            loop {
                if let Some(task) = state.task
                    && state.serial != seen
                {
                    seen = state.serial;
                    state.busy += 1;
                    break task;
                }
                state = shared
                    .wake
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        let outcome = catch_unwind(AssertUnwindSafe(|| shared.work(task)));
        let mut state = shared.state();
        if let Err(panic) = outcome {
            state.panic.get_or_insert(panic);
            shared.next.store(task.count, Ordering::Relaxed);
        }
        state.busy -= 1;
        if state.busy == 0 {
            shared.idle.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU32;

    use super::*;

    #[test]
    fn every_job_runs_once() {
        let helpers = Helpers::new("test-helper", 3);
        for round in 0..200 {
            let count = round % 40;
            let hits: Vec<AtomicU32> = (0..count).map(|_| AtomicU32::new(0)).collect();
            helpers.run(count, &|index| {
                hits[index].fetch_add(1, Ordering::Relaxed);
            });
            assert!(hits.iter().all(|hit| hit.load(Ordering::Relaxed) == 1));
        }
    }

    #[test]
    fn callers_on_several_threads_each_get_every_job() {
        let helpers = Helpers::new("test-helper", 2);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for round in 0..300 {
                        let count = 2 + round % 30;
                        let hits: Vec<AtomicU32> = (0..count).map(|_| AtomicU32::new(0)).collect();
                        helpers.run(count, &|index| {
                            hits[index].fetch_add(1, Ordering::Relaxed);
                        });
                        assert!(hits.iter().all(|hit| hit.load(Ordering::Relaxed) == 1));
                    }
                });
            }
        });
    }

    #[test]
    fn jobs_may_borrow_from_the_caller() {
        let helpers = Helpers::new("test-helper", 2);
        let mut slots: Vec<Mutex<Option<&mut u64>>> = Vec::new();
        let mut values = [1u64; 16];
        for value in &mut values {
            slots.push(Mutex::new(Some(value)));
        }
        helpers.run(slots.len(), &|index| {
            if let Some(value) = slots[index]
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
            {
                *value += index as u64;
            }
        });
        drop(slots);
        assert_eq!(values.iter().sum::<u64>(), 16 + 120);
    }

    #[test]
    fn a_panic_in_a_job_reaches_the_caller() {
        let helpers = Helpers::new("test-helper", 2);
        let caught = catch_unwind(AssertUnwindSafe(|| {
            helpers.run(64, &|index| {
                assert_ne!(index, 40, "job 40 fails");
                std::thread::sleep(std::time::Duration::from_micros(50));
            });
        }));
        assert!(caught.is_err());
        let hits = AtomicU32::new(0);
        helpers.run(8, &|_| {
            hits.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(hits.load(Ordering::Relaxed), 8);
    }
}
