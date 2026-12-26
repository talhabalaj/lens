//! A few threads for downloads that somebody is waiting for.

use std::sync::{Arc, Condvar, Mutex, PoisonError};

use crate::Hold as _;

type Job = Box<dyn FnOnce() + Send>;

/// Its threads end when this is dropped.
pub struct Pool(Arc<Waiting>);

struct Waiting {
    /// The last one is next: it is for the message that is open now. `None` once nobody wants any.
    jobs: Mutex<Option<Vec<Job>>>,
    changed: Condvar,
}

impl Pool {
    pub fn new(name: &str, threads: usize) -> Self {
        let waiting = Arc::new(Waiting {
            jobs: Mutex::new(Some(vec![])),
            changed: Condvar::new(),
        });
        for _ in 0..threads {
            let waiting = waiting.clone();
            std::thread::Builder::new()
                .name(name.into())
                .spawn(move || work(&waiting))
                .expect("the system can start threads");
        }
        Self(waiting)
    }

    pub fn run(&self, job: impl FnOnce() + Send + 'static) {
        if let Some(jobs) = &mut *self.0.jobs.hold() {
            jobs.push(Box::new(job));
        }
        self.0.changed.notify_one();
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        let left = self.0.jobs.hold().take();
        self.0.changed.notify_all();
        // Not while the others wait for the lock: a job may own something that takes time to end.
        drop(left);
    }
}

fn work(waiting: &Waiting) {
    loop {
        let jobs = waiting.jobs.hold();
        // Without a time limit, so that a thread with nothing to do costs nothing.
        let mut jobs = waiting
            .changed
            .wait_while(jobs, |jobs| jobs.as_ref().is_some_and(Vec::is_empty))
            .unwrap_or_else(PoisonError::into_inner);
        let Some(next) = jobs.as_mut().and_then(Vec::pop) else {
            return;
        };
        drop(jobs);
        next();
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc::channel, time::Duration};

    use super::Pool;

    const SOON: Duration = Duration::from_secs(2);

    #[test]
    fn its_threads_end_with_it_and_drop_what_waits() {
        let pool = Pool::new("test", 3);
        let threads = std::sync::Arc::downgrade(&pool.0);
        let (done, was_done) = channel();
        for number in 0..5 {
            let done = done.clone();
            pool.run(move || done.send(number).expect("the test waits"));
        }
        let mut all: Vec<i32> = (0..5)
            .map(|_| was_done.recv_timeout(SOON).expect("each job runs"))
            .collect();
        all.sort_unstable();
        assert_eq!(all, [0, 1, 2, 3, 4]);

        drop(pool);
        let start = std::time::Instant::now();
        while threads.strong_count() > 0 {
            assert!(start.elapsed() < SOON, "a thread is still there");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn what_has_not_begun_is_dropped() {
        let pool = Pool::new("test", 1);
        let (go, may_go) = channel::<()>();
        let (began, has_begun) = channel();
        pool.run(move || {
            began.send(()).expect("the test waits");
            let _ = may_go.recv_timeout(SOON);
        });
        has_begun.recv_timeout(SOON).expect("the first job runs");
        let (ran, has_run) = channel();
        pool.run(move || ran.send(()).expect("the test waits"));
        drop(pool);
        go.send(()).expect("the first job waits");
        // The other end went away with the job, unused.
        assert!(has_run.recv_timeout(SOON).is_err());
    }
}
