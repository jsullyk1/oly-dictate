//! Cancellable background inference. Dropped jobs cannot publish stale UI results.
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub struct Control {
    cancelled: AtomicBool,
    started: Instant,
    timeout: Duration,
}

impl Control {
    pub fn stopped(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed) || self.started.elapsed() >= self.timeout
    }

    pub fn check(&self) -> Result<(), String> {
        if self.cancelled.load(Ordering::Relaxed) {
            Err("Cancelled.".into())
        } else if self.started.elapsed() >= self.timeout {
            Err("Local inference timed out. Try a shorter input or a smaller model.".into())
        } else {
            Ok(())
        }
    }
}

pub struct Job<T> {
    pub events: mpsc::Receiver<Result<T, String>>,
    control: Arc<Control>,
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.control.cancelled.store(true, Ordering::Relaxed);
    }
}

pub fn spawn<T: Send + 'static>(
    work: impl FnOnce(Arc<Control>) -> Result<T, String> + Send + 'static,
    wake: impl Fn() + Send + 'static,
) -> Job<T> {
    let (sender, events) = mpsc::channel();
    let control = Arc::new(Control {
        cancelled: AtomicBool::new(false),
        started: Instant::now(),
        timeout: Duration::from_secs(300),
    });
    let stop = control.clone();
    thread::spawn(move || {
        let result = work(stop.clone()).and_then(|value| stop.check().map(|()| value));
        if !stop.cancelled.load(Ordering::Relaxed) {
            let _ = sender.send(result);
            wake();
        }
    });
    Job { events, control }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dropping_job_signals_cancellation() {
        let (sender, receiver) = mpsc::channel();
        let job = spawn(
            move |stop| {
                sender.send(stop.clone()).unwrap();
                Ok(())
            },
            || {},
        );
        let stop = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        drop(job);
        assert!(stop.stopped());
        assert!(stop.check().is_err());
    }

    #[test]
    fn timeout_and_worker_errors() {
        let control = Control {
            cancelled: AtomicBool::new(false),
            started: Instant::now(),
            timeout: Duration::ZERO,
        };
        assert!(control.check().unwrap_err().contains("timed out"));
        let job: Job<()> = spawn(|_| Err("worker error".into()), || {});
        assert_eq!(
            job.events
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .unwrap_err(),
            "worker error"
        );
    }
}
