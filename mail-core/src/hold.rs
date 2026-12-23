use std::sync::{Mutex, MutexGuard, PoisonError};

/// Takes a lock also after another thread panicked while it had it. What the locks here protect stays
/// usable then: a change to the database that did not finish is rolled back, and the rest are single
/// values. `unwrap` would let one mistake stop everything that needs the same lock.
pub trait Hold<T> {
    fn hold(&self) -> MutexGuard<'_, T>;
}

impl<T> Hold<T> for Mutex<T> {
    fn hold(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_elsewhere_does_not_spread() {
        let lock = Mutex::new(1);
        std::thread::scope(|scope| {
            let broken = scope.spawn(|| {
                let _held = lock.lock().unwrap();
                panic!("on purpose");
            });
            assert!(broken.join().is_err());
        });
        assert!(lock.is_poisoned());
        assert_eq!(*lock.hold(), 1);
    }
}
