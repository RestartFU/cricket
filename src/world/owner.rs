use std::{
    fmt,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    time::Duration,
};
use tokio::sync::{mpsc, oneshot, watch};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskStatus {
    Pending,
    Running,
    Complete,
    Cancelled,
    Panicked,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskError {
    Cancelled,
    Panicked,
    Closed,
}

impl fmt::Display for TaskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "world: scheduled task cancelled",
            Self::Panicked => "world: scheduled task panicked",
            Self::Closed => "world: world closed",
        })
    }
}
impl std::error::Error for TaskError {}

type State = watch::Sender<TaskStatus>;
type Job<T> = Box<dyn FnOnce(&mut T) + Send>;

fn begin(state: &State, next: TaskStatus) -> bool {
    state.send_if_modified(|s| {
        if *s != TaskStatus::Pending {
            return false;
        }
        *s = next;
        true
    })
}

struct Pending(State);
impl Drop for Pending {
    fn drop(&mut self) {
        begin(&self.0, TaskStatus::Closed);
    }
}

pub struct Task<R> {
    state: State,
    result: oneshot::Receiver<std::thread::Result<R>>,
}
impl<R> Task<R> {
    pub fn status(&self) -> TaskStatus {
        *self.state.borrow()
    }
    pub fn cancel(&self) -> bool {
        begin(&self.state, TaskStatus::Cancelled)
    }
    pub async fn wait(self) -> Result<R, TaskError> {
        self.finish(false).await
    }
    async fn finish(self, rethrow: bool) -> Result<R, TaskError> {
        let mut status = self.state.subscribe();
        let _ = status
            .wait_for(|s| !matches!(s, TaskStatus::Pending | TaskStatus::Running))
            .await;
        match self.status() {
            TaskStatus::Cancelled => Err(TaskError::Cancelled),
            TaskStatus::Closed => Err(TaskError::Closed),
            _ => match self.result.await {
                Ok(Ok(result)) => Ok(result),
                Ok(Err(payload)) if rethrow => resume_unwind(payload),
                Ok(Err(_)) => Err(TaskError::Panicked),
                Err(_) => Err(TaskError::Closed),
            },
        }
    }
}

pub struct WorldOwner<T> {
    queue: mpsc::UnboundedSender<Job<T>>,
    closing: watch::Sender<bool>,
}
impl<T> Clone for WorldOwner<T> {
    fn clone(&self) -> Self {
        Self {
            queue: self.queue.clone(),
            closing: self.closing.clone(),
        }
    }
}

impl<T: Send + 'static> WorldOwner<T> {
    pub fn new(mut state: T) -> Self {
        let (queue, mut jobs) = mpsc::unbounded_channel::<Job<T>>();
        let (closing, mut shutdown) = watch::channel(false);
        tokio::spawn(async move {
            let mut ready = Vec::new();
            loop {
                tokio::select! {
                    biased;
                    _=shutdown.changed()=>break,
                    count = jobs.recv_many(&mut ready, 256) => {
                        if count == 0 {
                            break;
                        }
                        for callback in ready.drain(..) {
                            if shutdown.has_changed().unwrap_or(true) {
                                return;
                            }
                            callback(&mut state);
                        }
                    }
                }
            }
        });
        Self { queue, closing }
    }
    pub fn is_closed(&self) -> bool {
        *self.closing.borrow() || self.queue.is_closed()
    }
    pub async fn close(&self) {
        self.closing.send_replace(true);
        self.queue.closed().await;
    }
    pub fn schedule<R: Send + 'static>(
        &self,
        callback: impl FnOnce(&mut T) -> R + Send + 'static,
    ) -> Task<R> {
        self.schedule_after(Duration::ZERO, callback)
    }
    pub fn schedule_after<R: Send + 'static>(
        &self,
        delay: Duration,
        callback: impl FnOnce(&mut T) -> R + Send + 'static,
    ) -> Task<R> {
        let (tx, result) = oneshot::channel();
        let (state, mut status) = watch::channel(TaskStatus::Pending);
        let pending = Pending(state.clone());
        let task = Task { state, result };
        let job: Job<T> = Box::new(move |owner| {
            if begin(&pending.0, TaskStatus::Running) {
                let outcome = catch_unwind(AssertUnwindSafe(|| callback(owner)));
                let done = if outcome.is_ok() {
                    TaskStatus::Complete
                } else {
                    TaskStatus::Panicked
                };
                let _ = tx.send(outcome);
                pending.0.send_replace(done);
            }
        });
        let mut shutdown = self.closing.subscribe();
        if self.is_closed() {
            return task;
        }
        if delay.is_zero() {
            let _ = self.queue.send(job);
        } else {
            let sender = self.queue.downgrade();
            tokio::spawn(async move {
                tokio::select! {
                    _=status.changed()=>{},
                    _=shutdown.changed()=>{},
                    _=tokio::time::sleep(delay)=>if let Some(queue)=sender.upgrade(){
                        let _=queue.send(job);
                    }
                }
            });
        }
        task
    }
    pub async fn call<R: Send + 'static>(
        &self,
        callback: impl FnOnce(&mut T) -> R + Send + 'static,
    ) -> Result<R, TaskError> {
        struct CancelOnDrop(State);
        impl Drop for CancelOnDrop {
            fn drop(&mut self) {
                begin(&self.0, TaskStatus::Cancelled);
            }
        }
        let task = self.schedule(callback);
        let _guard = CancelOnDrop(task.state.clone());
        task.finish(true).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pending_work_can_be_cancelled_and_shutdown_stops_timers() {
        let owner = WorldOwner::new(Vec::<i32>::new());
        let delayed = owner.schedule_after(Duration::from_secs(60), |state| state.push(99));
        assert!(delayed.cancel());
        assert!(!delayed.cancel());
        assert_eq!(delayed.wait().await, Err(TaskError::Cancelled));
        owner.schedule(|state| state.push(1));
        assert_eq!(owner.call(|state| state.clone()).await, Ok(vec![1]));
        let pending = owner.schedule_after(Duration::from_secs(60), |state| state.push(2));
        owner.close().await;
        assert_eq!(pending.wait().await, Err(TaskError::Closed));
        assert_eq!(owner.call(|_| 0).await, Err(TaskError::Closed));
    }

    #[tokio::test]
    async fn backlog_preserves_order_and_skips_cancelled_work() {
        let owner = WorldOwner::new(Vec::new());
        let tasks: Vec<_> = (0..1024)
            .map(|i| owner.schedule(move |values| values.push(i)))
            .collect();
        assert!(tasks[255].cancel());
        assert!(tasks[256].cancel());
        let expected: Vec<_> = (0..1024).filter(|&i| i != 255 && i != 256).collect();
        assert_eq!(owner.call(std::mem::take).await, Ok(expected));
        owner.close().await;
    }

    #[tokio::test]
    async fn nested_work_survives_callback_failure() {
        let owner = WorldOwner::new(0);
        let nested = owner.clone();
        let task: Task<()> = owner.schedule(move |value| {
            *value = 1;
            nested.schedule(|state| *state += 3);
            panic!("scheduled panic");
        });
        assert_eq!(task.wait().await, Err(TaskError::Panicked));
        assert_eq!(owner.call(|state| *state).await, Ok(4));
        owner.close().await;
    }
}
