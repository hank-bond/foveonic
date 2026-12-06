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
    use foveonic::platform::sync::Waiters;
    use std::sync::Arc;
    use std::time::Duration;

    /// Each channel has its own waiters, which a send, receive or drop on it wakes.
    pub struct Sender<T> {
        channel: crossbeam_channel::Sender<T>,
        waiters: Arc<Waiters>,
    }
    pub struct Receiver<T> {
        channel: crossbeam_channel::Receiver<T>,
        waiters: Arc<Waiters>,
    }
    impl<T> Clone for Sender<T> {
        fn clone(&self) -> Self {
            Self {
                channel: self.channel.clone(),
                waiters: self.waiters.clone(),
            }
        }
    }
    impl<T> Clone for Receiver<T> {
        fn clone(&self) -> Self {
            Self {
                channel: self.channel.clone(),
                waiters: self.waiters.clone(),
            }
        }
    }
    fn pair<T>(
        (channel, receiving): (crossbeam_channel::Sender<T>, crossbeam_channel::Receiver<T>),
    ) -> (Sender<T>, Receiver<T>) {
        let waiters = Arc::new(Waiters::new());
        (
            Sender {
                channel,
                waiters: waiters.clone(),
            },
            Receiver {
                channel: receiving,
                waiters,
            },
        )
    }
    pub fn bounded<T>(capacity: usize) -> (Sender<T>, Receiver<T>) {
        pair(crossbeam_channel::bounded(capacity))
    }
    pub fn unbounded<T>() -> (Sender<T>, Receiver<T>) {
        pair(crossbeam_channel::unbounded())
    }

    impl<T> Sender<T> {
        pub fn try_send(&self, value: T) -> Result<(), TrySendError<T>> {
            let sent = self.channel.try_send(value);
            // Only a send changes what waiters see. Waking on a full channel
            // would let two blocked senders wake each other without end.
            if sent.is_ok() {
                self.waiters.wake_all();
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
                self.waiters.wait(None);
            }
        }
    }
    impl<T> Drop for Sender<T> {
        fn drop(&mut self) {
            // The last sender's drop disconnects the channel for waiting receivers.
            self.waiters.wake_all();
        }
    }
    impl<T> Receiver<T> {
        pub fn is_empty(&self) -> bool {
            self.channel.is_empty()
        }
        pub fn try_recv(&self) -> Result<T, TryRecvError> {
            let received = self.channel.try_recv();
            if received.is_ok() {
                self.waiters.wake_all();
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
                    Err(TryRecvError::Empty) => self.waiters.wait(None),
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
                self.waiters.wait(Some(left));
            }
        }
    }
    impl<T> Drop for Receiver<T> {
        fn drop(&mut self) {
            self.waiters.wake_all();
        }
    }

    /// Selection over these channels, which waits on the waiters of each one.
    pub struct Select<'a> {
        select: crossbeam_channel::Select<'a>,
        waiters: Vec<&'a Waiters>,
    }
    impl<'a> Select<'a> {
        pub fn new() -> Self {
            Self {
                select: crossbeam_channel::Select::new(),
                waiters: Vec::new(),
            }
        }
        pub fn recv<T>(&mut self, receiver: &'a Receiver<T>) -> usize {
            self.waiters.push(&receiver.waiters);
            self.select.recv(&receiver.channel)
        }
        pub fn send<T>(&mut self, sender: &'a Sender<T>) -> usize {
            self.waiters.push(&sender.waiters);
            self.select.send(&sender.channel)
        }
    }
    /// A ready operation. Completing it wakes that channel's other waiters.
    pub struct SelectedOperation<'a>(crossbeam_channel::SelectedOperation<'a>);
    impl SelectedOperation<'_> {
        pub fn index(&self) -> usize {
            self.0.index()
        }
        pub fn recv<T>(self, receiver: &Receiver<T>) -> Result<T, RecvError> {
            let received = self.0.recv(&receiver.channel);
            receiver.waiters.wake_all();
            received
        }
        pub fn send<T>(self, sender: &Sender<T>, value: T) -> Result<(), SendError<T>> {
            let sent = self.0.send(&sender.channel, value);
            sender.waiters.wake_all();
            sent
        }
    }
    #[track_caller]
    pub fn select<'a>(select: &mut Select<'a>) -> SelectedOperation<'a> {
        loop {
            if let Ok(operation) = select.select.try_select() {
                return SelectedOperation(operation);
            }
            Waiters::wait_any(&select.waiters, None);
        }
    }
}
