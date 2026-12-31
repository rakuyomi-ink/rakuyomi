use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{bail, Context as _, Result};
use serde_json::Value as JsonValue;

use crate::resource_usage::ResourceRegistry;
use crate::source::source_settings::SourceSettings;

pub(super) struct WorkerRequest {
    pub(super) method: String,
    pub(super) args: String,
    pub(super) reply: Sender<Result<String>>,
}

struct WorkerHandle {
    tx: Sender<WorkerRequest>,
    thread: JoinHandle<()>,
}

pub(super) type WorkerLoopFn = fn(
    Receiver<WorkerRequest>,
    &str,
    &str,
    &JsonValue,
    Arc<Mutex<SourceSettings>>,
    Duration,
    ResourceRegistry,
) -> Result<()>;

#[derive(Clone, Copy)]
pub(super) struct WorkerConfig {
    thread_name: &'static str,
    spawn_context: &'static str,
    log_suffix: &'static str,
}

pub(super) const DART_WORKER_CONFIG: WorkerConfig = WorkerConfig {
    thread_name: "mangayomi-worker",
    spawn_context: "failed to spawn MangaYomi extension worker thread",
    log_suffix: "",
};

pub(super) const JS_WORKER_CONFIG: WorkerConfig = WorkerConfig {
    thread_name: "mangayomi-js-worker",
    spawn_context: "failed to spawn MangaYomi JS extension worker thread",
    log_suffix: " JS",
};

pub(super) struct WorkerRuntime {
    code: String,
    metadata: JsonValue,
    prefs: Arc<Mutex<SourceSettings>>,
    timeout: Duration,
    worker: Mutex<Option<WorkerHandle>>,
    source_id: String,
    usage: ResourceRegistry,
    worker_loop: WorkerLoopFn,
    config: WorkerConfig,
}

impl WorkerRuntime {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        source_id: String,
        code: String,
        metadata: JsonValue,
        prefs: Arc<Mutex<SourceSettings>>,
        timeout: Duration,
        usage: ResourceRegistry,
        worker_loop: WorkerLoopFn,
        config: WorkerConfig,
    ) -> Self {
        Self {
            code,
            metadata,
            prefs,
            timeout,
            worker: Mutex::new(None),
            source_id,
            usage,
            worker_loop,
            config,
        }
    }

    pub(super) fn stop_worker(&self) {
        let Ok(mut worker) = self.worker.lock() else {
            return;
        };
        *worker = None;
    }

    pub(super) fn invoke(&self, method: &str, args: Vec<JsonValue>) -> Result<JsonValue> {
        let mut attempts = 0;
        loop {
            let reply_rx = {
                let mut worker = self.worker.lock().unwrap();
                let needs_restart = worker
                    .as_ref()
                    .map(|w| w.thread.is_finished())
                    .unwrap_or(true);
                if needs_restart {
                    *worker = None;
                    drop(worker);
                    self.start_worker()?;
                    continue;
                }
                let (reply_tx, reply_rx) = channel();
                worker
                    .as_ref()
                    .unwrap()
                    .tx
                    .send(WorkerRequest {
                        method: method.to_string(),
                        args: serde_json::to_string(&args).unwrap_or_else(|_| "[]".to_string()),
                        reply: reply_tx,
                    })
                    .context("failed to send request to extension worker")?;
                reply_rx
            };

            match reply_rx.recv_timeout(self.timeout) {
                Ok(result) => {
                    let json = result?;
                    return serde_json::from_str(&json).context("extension returned invalid JSON");
                }
                Err(_) => {
                    log::warn!(
                        "MangaYomi{} extension call `{}` timed out; restarting the runtime",
                        self.config.log_suffix,
                        method
                    );
                    let mut worker = self.worker.lock().unwrap();
                    *worker = None;
                    attempts += 1;
                    if attempts >= 2 {
                        bail!("extension call `{}` timed out twice", method);
                    }
                }
            }
        }
    }

    fn start_worker(&self) -> Result<()> {
        let source_id = self.source_id.clone();
        let code = self.code.clone();
        let metadata = self.metadata.clone();
        let prefs = self.prefs.clone();
        let timeout = self.timeout;
        let usage = self.usage.clone();
        let worker_loop = self.worker_loop;
        let config = self.config;

        let (tx, rx) = channel();
        let thread = std::thread::Builder::new()
            .name(config.thread_name.to_string())
            .spawn(move || {
                if let Err(err) =
                    worker_loop(rx, &source_id, &code, &metadata, prefs, timeout, usage)
                {
                    log::warn!(
                        "MangaYomi{} extension worker exited: {:#}",
                        config.log_suffix,
                        err
                    );
                }
            })
            .context(config.spawn_context)?;
        *self.worker.lock().unwrap() = Some(WorkerHandle { tx, thread });
        Ok(())
    }
}
