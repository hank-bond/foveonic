//! Spike: crossbeam channels whose blocking calls give way to other tasks in a browser.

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
    use super::{RecvError, SendError, TryRecvError, TrySendError};
    pub use crossbeam_channel::{Select, SelectedOperation};
    use foveonic::platform::pause;
    use std::ops::Deref;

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
    // Non-blocking calls and selection use the real channel underneath.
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
    impl<T> Sender<T> {
        #[track_caller]
        pub fn send(&self, mut value: T) -> Result<(), SendError<T>> {
            let mut attempt = 0;
            loop {
                match self.0.try_send(value) {
                    Ok(()) => return Ok(()),
                    Err(TrySendError::Disconnected(value)) => return Err(SendError(value)),
                    Err(TrySendError::Full(returned)) => value = returned,
                }
                pause(attempt);
                attempt += 1;
            }
        }
    }
    impl<T> Receiver<T> {
        #[track_caller]
        pub fn recv(&self) -> Result<T, RecvError> {
            let mut attempt = 0;
            loop {
                match self.0.try_recv() {
                    Ok(value) => return Ok(value),
                    Err(TryRecvError::Disconnected) => return Err(RecvError),
                    Err(TryRecvError::Empty) => pause(attempt),
                }
                attempt += 1;
            }
        }
    }
    #[track_caller]
    pub fn select<'a>(select: &mut Select<'a>) -> SelectedOperation<'a> {
        let mut attempt = 0;
        loop {
            if let Ok(operation) = select.try_select() {
                return operation;
            }
            pause(attempt);
            attempt += 1;
        }
    }
}
