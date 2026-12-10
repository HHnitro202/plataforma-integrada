use anyhow::{Context, Result};
use std::{future::Future, time::Duration};
use tokio::{
    signal::unix::{signal, Signal, SignalKind},
    sync::watch,
    task::JoinHandle,
};

pub struct Shutdown {
    interrupt: Signal,
    terminate: Signal,
    stop: watch::Sender<bool>,
    limit: Duration,
}

impl Shutdown {
    pub fn install() -> Result<Self> {
        let seconds = platform_web::runtime_shutdown_seconds()?;
        Ok(Self {
            interrupt: signal(SignalKind::interrupt()).context("Cannot register SIGINT")?,
            terminate: signal(SignalKind::terminate()).context("Cannot register SIGTERM")?,
            stop: watch::channel(false).0,
            limit: Duration::from_secs(seconds),
        })
    }

    pub fn receiver(&self) -> watch::Receiver<bool> {
        self.stop.subscribe()
    }

    pub fn limit(&self) -> Duration {
        self.limit
    }

    async fn signal(&mut self) {
        tokio::select! {
            _ = self.interrupt.recv() => {},
            _ = self.terminate.recv() => {},
        }
    }

    pub async fn supervise<F>(
        mut self,
        service: F,
        worker: Option<JoinHandle<()>>,
        pool: sqlx::PgPool,
    ) -> Result<()>
    where
        F: Future<Output = Result<()>>,
    {
        tokio::pin!(service);
        let finished = tokio::select! {
            biased;
            _ = self.signal() => None,
            result = &mut service => Some(result),
        };
        eprintln!(
            "Stopping platform services (deadline {} s)",
            self.limit.as_secs()
        );
        self.stop.send_replace(true);
        let result = if let Some(finished) = finished {
            // A service error must still shut down its sibling and close the pool.
            tokio::time::timeout(self.limit, async {
                if let Some(worker) = worker {
                    let _ = worker.await;
                }
                pool.close().await;
                finished
            })
            .await
        } else {
            tokio::time::timeout(self.limit, async {
                let (result, ()) = tokio::join!(&mut service, async {
                    if let Some(worker) = worker {
                        let _ = worker.await;
                    }
                });
                pool.close().await;
                result
            })
            .await
        };
        match result {
            Ok(result) => result,
            Err(_) => {
                eprintln!("Platform shutdown deadline reached; incomplete imports will be recovered from the queue");
                Ok(())
            }
        }
    }
}

pub async fn requested(mut stop: watch::Receiver<bool>) {
    let _ = stop.wait_for(|requested| *requested).await;
}
