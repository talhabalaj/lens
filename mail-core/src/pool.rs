//! A few threads for downloads that somebody is waiting for.

use std::{
    sync::{Arc, Condvar, Mutex, PoisonError, Weak},
    time::Duration,
};

use crate::Hold as _;

type Job = Box<dyn FnOnce() + Send>;

/// Its threads end when this is dropped.
pub struct Pool(Arc<Waiting>);

#[derive(Default)]
struct Waiting {
    /// The last one is next: it is for the message that is open now.
    jobs: Mutex<Vec<Job>>,
    added: Condvar,
}

impl Pool {
    pub fn new(name: &str, threads: usize) -> Self {
        let waiting = Arc::new(Waiting::default());
        for _ in 0..threads {
            let waiting = Arc::downgrade(&waiting);
            std::thread::Builder::new()
                .name(name.into())
                .spawn(move || work(&waiting))
                .expect("the system can start threads");
        }
        Self(waiting)
    }

    pub fn run(&self, job: impl FnOnce() + Send + 'static) {
        self.0.jobs.hold().push(Box::new(job));
        self.0.added.notify_one();
    }
}

fn work(waiting: &Weak<Waiting>) {
    while let Some(waiting) = waiting.upgrade() {
        let jobs = waiting.jobs.hold();
        // Looks up now and then to see whether the app still wants anything.
        let (mut jobs, _) = waiting
            .added
            .wait_timeout_while(jobs, Duration::from_secs(5), |jobs| jobs.is_empty())
            .unwrap_or_else(PoisonError::into_inner);
        let next = jobs.pop();
        drop(jobs);
        drop(waiting);
        if let Some(job) = next {
            job();
        }
    }
}
