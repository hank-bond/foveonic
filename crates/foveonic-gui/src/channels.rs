//! Crossbeam channels whose blocking calls park the task in a browser, where every thread is a cooperative task.

// Callers name these beside the channel types, on either target.
#[allow(unused_imports)]
pub use crossbeam_channel::{RecvError, RecvTimeoutError, SendError, TryRecvError, TrySendError};

#[cfg(not(target_arch = "wasm32"))]
pub use crossbeam_channel::{bounded, unbounded, Receiver, Select, SelectedOperation, Sender};

/// Wait for one registered operation to become ready.
#[cfg(not(target_arch = "wasm32"))]
pub fn select<'a>(select: &mut Select<'a>) -> SelectedOperation<'a> {
    select.select()
}

#[cfg(target_arch = "wasm32")]
pub use browser::*;
#[cfg(target_arch = "wasm32")]
mod browser {
    use super::{RecvError, RecvTimeoutError, SendError, TryRecvError, TrySendError};
    pub use crossbeam_channel::{Select, SelectedOperation};
    use foveonic::platform::sync::Waiters;
    use std::ops::Deref;
    use std::time::Duration;

    pub struct Sender<T>(crossbeam_channel::Sender<T>);
    pub struct Receiver<T>(crossbeam_channel::Receiver<T>);
    impl<T> Clone for Sender<T> {
        fn clone(&self) -> Self {
            Self(self.0.clone())
        }
    }
    impl<T> Clone for Receiver<T> {
        fn clone(&self) -> Self {
            Self(self.0.clone())
        }
    }
    // Length queries and selection use the real channel underneath.
    impl<T> Deref for Sender<T> {
        type Target = crossbeam_channel::Sender<T>;
        fn deref(&self) -> &Self::Target {
            &self.0
        }
    }
    impl<T> Deref for Receiver<T> {
        type Target = crossbeam_channel::Receiver<T>;
        fn deref(&self) -> &Self::Target {
            &self.0
        }
    }
    pub fn bounded<T>(capacity: usize) -> (Sender<T>, Receiver<T>) {
        let (sender, receiver) = crossbeam_channel::bounded(capacity);
        (Sender(sender), Receiver(receiver))
    }
    pub fn unbounded<T>() -> (Sender<T>, Receiver<T>) {
        let (sender, receiver) = crossbeam_channel::unbounded();
        (Sender(sender), Receiver(receiver))
    }
    /// Every channel shares one waiter list. A send or receive on any channel
    /// wakes all blocked channel calls, which recheck their own channel.
    static WAITERS: Waiters = Waiters::new();

    impl<T> Sender<T> {
        pub fn try_send(&self, value: T) -> Result<(), TrySendError<T>> {
            let sent = self.0.try_send(value);
            // Only a send changes what waiters see. Waking on a full channel
            // would let two blocked senders wake each other without end.
            if sent.is_ok() {
                WAITERS.wake_all();
            }
            sent
        }
        #[track_caller]
        pub fn send(&self, mut value: T) -> Result<(), SendError<T>> {
            loop {
                match self.try_send(value) {
                    Ok(()) => return Ok(()),
                    Err(TrySendError::Disconnected(value)) => return Err(SendError(value)),
                    Err(TrySendError::Full(returned)) => value = returned,
                }
                WAITERS.wait(None);
            }
        }
    }
    impl<T> Drop for Sender<T> {
        fn drop(&mut self) {
            // The last sender's drop disconnects the channel for waiting receivers.
            WAITERS.wake_all();
        }
    }
    impl<T> Receiver<T> {
        pub fn try_recv(&self) -> Result<T, TryRecvError> {
            let received = self.0.try_recv();
            if received.is_ok() {
                WAITERS.wake_all();
            }
            received
        }
        pub fn try_iter(&self) -> impl Iterator<Item = T> + '_ {
            std::iter::from_fn(|| self.try_recv().ok())
        }
        #[track_caller]
        pub fn recv(&self) -> Result<T, RecvError> {
            loop {
                match self.try_recv() {
                    Ok(value) => return Ok(value),
                    Err(TryRecvError::Disconnected) => return Err(RecvError),
                    Err(TryRecvError::Empty) => WAITERS.wait(None),
                }
            }
        }
        #[track_caller]
        pub fn recv_timeout(&self, timeout: Duration) -> Result<T, RecvTimeoutError> {
            let began = web_time::Instant::now();
            loop {
                match self.try_recv() {
                    Ok(value) => return Ok(value),
                    Err(TryRecvError::Disconnected) => return Err(RecvTimeoutError::Disconnected),
                    Err(TryRecvError::Empty) => {}
                }
                let Some(left) = timeout.checked_sub(began.elapsed()) else {
                    return Err(RecvTimeoutError::Timeout);
                };
                WAITERS.wait(Some(left));
            }
        }
    }
    impl<T> Drop for Receiver<T> {
        fn drop(&mut self) {
            WAITERS.wake_all();
        }
    }
    /// The caller completes the operation before this task next gives way, so
    /// waking now is soon enough for a sender waiting on the room it makes.
    #[track_caller]
    pub fn select<'a>(select: &mut Select<'a>) -> SelectedOperation<'a> {
        loop {
            if let Ok(operation) = select.try_select() {
                WAITERS.wake_all();
                return operation;
            }
            WAITERS.wait(None);
        }
    }
}
