use std::{future::Future, sync::OnceLock};

use tokio::runtime::{Builder, Handle, Runtime, RuntimeFlavor};

fn rt() -> &'static Runtime {
    static RT: OnceLock<Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to build global Tokio runtime")
    })
}

/// Run an async future from sync code safely.
/// If already inside a Tokio runtime, it will use that runtime.
pub fn block_on<F, T>(fut: F) -> T
where
    F: Future<Output = T> + Send,
    T: Send,
{
    match Handle::try_current() {
        // Already inside a Tokio runtime
        Ok(h) => match h.runtime_flavor() {
            // Use block_in_place so other tasks keep running.
            RuntimeFlavor::MultiThread => tokio::task::block_in_place(|| rt().block_on(fut)),
            // Spawn a new thread to avoid freezing a single-thread runtime.
            RuntimeFlavor::CurrentThread | _ => std::thread::scope(|s| {
                s.spawn(|| rt().block_on(fut))
                    .join()
                    .expect("thread panicked")
            }),
        },
        // Outside Tokio: block normally.
        Err(_) => rt().block_on(fut),
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, thread, time::Duration};

    use super::block_on;

    fn returns_after_timer() -> i32 {
        block_on(async {
            tokio::time::sleep(Duration::from_millis(5)).await;
            7
        })
    }

    fn finish_within(limit: Duration, work: impl FnOnce() -> i32 + Send + 'static) -> i32 {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(work());
        });
        rx.recv_timeout(limit)
            .expect("block_on did not finish before the timeout")
    }

    #[test]
    fn outside_a_runtime_returns_the_future_value() {
        assert_eq!(block_on(async { 11 }), 11);
        assert_eq!(returns_after_timer(), 7);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn multi_thread_runtime_returns_the_future_value() {
        assert_eq!(block_on(async { 11 }), 11);
        assert_eq!(returns_after_timer(), 7);
    }

    #[test]
    fn current_thread_runtime_returns_without_deadlocking() {
        let value = finish_within(Duration::from_secs(5), || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("current-thread runtime");
            runtime.block_on(async {
                block_on(async {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    13
                })
            })
        });
        assert_eq!(value, 13);
    }
}
