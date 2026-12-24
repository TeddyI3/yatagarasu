//! The message of "undo send": one at a time, it waits here until the page releases it or takes it
//! back. It is kept on this side so that closing the window cannot lose it.

use crate::i18n;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

pub struct Outbox<T> {
    inner: Mutex<Inner<T>>,
    idle: Condvar,
}

struct Inner<T> {
    waiting: Option<T>,
    /// messages leaving right now
    sending: usize,
}

impl<T> Default for Outbox<T> {
    fn default() -> Self {
        Self { inner: Mutex::new(Inner { waiting: None, sending: 0 }), idle: Condvar::new() }
    }
}

impl<T> Outbox<T> {
    fn lock(&self) -> MutexGuard<'_, Inner<T>> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn hold(&self, message: T) -> Result<(), String> {
        let mut inner = self.lock();
        if inner.waiting.is_some() {
            return Err(i18n::t("Another message is still leaving: try again in a moment").into());
        }
        inner.waiting = Some(message);
        Ok(())
    }

    /// False: there is nothing to take back any more.
    pub fn take_back(&self) -> bool {
        self.lock().waiting.take().is_some()
    }

    /// Sends the waiting message with `send`; None if there is none. It leaves the outbox first, so
    /// that nobody else can send it too.
    pub fn release<R>(&self, send: impl FnOnce(&T) -> R) -> Option<R> {
        let message = {
            let mut inner = self.lock();
            let message = inner.waiting.take()?;
            inner.sending += 1;
            message
        };
        /// also if `send` panics: the app must be able to close
        struct Done<'a, T>(&'a Outbox<T>);
        impl<T> Drop for Done<'_, T> {
            fn drop(&mut self) {
                self.0.lock().sending -= 1;
                self.0.idle.notify_all();
            }
        }
        let _done = Done(self);
        Some(send(&message))
    }

    pub fn busy(&self) -> bool {
        let inner = self.lock();
        inner.waiting.is_some() || inner.sending > 0
    }

    /// Waits for what is leaving, at most `limit`.
    pub fn wait_idle(&self, limit: Duration) {
        let _ = self.idle.wait_timeout_while(self.lock(), limit, |inner| inner.sending > 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{mpsc, Arc};

    #[test]
    fn a_message_leaves_once_or_is_taken_back() {
        let o = Outbox::default();
        o.hold("a").unwrap();
        assert!(o.hold("b").is_err(), "one at a time");
        assert!(o.busy() && o.take_back());
        assert!(!o.busy() && !o.take_back());
        assert_eq!(o.release(|m| *m), None, "taken back: it does not leave");

        o.hold("c").unwrap();
        assert_eq!(o.release(|m| *m), Some("c"));
        assert_eq!(o.release(|m| *m), None);
        assert!(!o.take_back() && !o.busy());
    }

    #[test]
    fn closing_waits_for_the_message_that_is_leaving() {
        let o = Arc::new(Outbox::default());
        o.hold(1).unwrap();
        let (started, begun) = mpsc::channel();
        let (go, wait) = mpsc::channel::<()>();
        let sender = {
            let o = o.clone();
            std::thread::spawn(move || o.release(|_| (started.send(()).unwrap(), wait.recv().unwrap())))
        };
        begun.recv().unwrap();
        assert!(o.busy() && !o.take_back(), "too late to take it back");
        o.wait_idle(Duration::from_millis(20));
        assert!(o.busy(), "it does not wait for ever");
        go.send(()).unwrap();
        o.wait_idle(Duration::from_secs(5));
        assert!(!o.busy());
        sender.join().unwrap();
    }
}
