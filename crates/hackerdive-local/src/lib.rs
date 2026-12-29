//! Built-in local AI for Hacker Dive.
//!
//! - [`hf`]: search Hugging Face and list a model's GGUF builds.
//! - [`library`]: download (with resume and SHA-256 checks), import and delete models.
//! - [`fit`] and [`hardware`]: say before downloading whether a model will run here.
//! - [`engine`]: run the chosen model on this computer with the bundled llama.cpp engine.
//!
//! Nothing here needs an account, an API key or a separate app.

pub mod catalog;
pub mod engine;
pub mod fit;
pub mod gguf_name;
pub mod hardware;
pub mod hf;
pub mod library;
pub mod skills;
pub mod training;

use anyhow::{anyhow, Result};
use engine::{Endpoint, Engine, EngineSettings};
use library::{DownloadJob, DownloadPlan, InstalledModel, JobState, Library};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

/// Folder name under the per-user data folder.
pub const DATA_FOLDER: &str = "HackerDive";

pub fn fmt_bytes(b: u64) -> String {
    let b = b as f64;
    const K: f64 = 1024.0;
    if b >= K * K * K {
        format!("{:.1} GB", b / (K * K * K))
    } else if b >= K * K {
        format!("{:.0} MB", b / (K * K))
    } else if b >= K {
        format!("{:.0} KB", b / K)
    } else {
        format!("{b:.0} B")
    }
}

pub fn fmt_eta(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s left"),
        60..=3599 => format!("{} min left", secs / 60),
        _ => format!("{}h {}m left", secs / 3600, (secs % 3600) / 60),
    }
}

struct Job {
    info: Arc<parking_lot::Mutex<DownloadJob>>,
    cancel: Arc<AtomicBool>,
}

/// Shared state for models, downloads and the engine. One per process.
pub struct Hub {
    pub library: Arc<Library>,
    pub engine: Engine,
    http: reqwest::Client,
    jobs: parking_lot::Mutex<Vec<Job>>,
    hardware: parking_lot::RwLock<hardware::Hardware>,
    revision: AtomicU64,
    changes: tokio::sync::watch::Sender<u64>,
}

static HUB: OnceLock<Arc<Hub>> = OnceLock::new();

pub fn hub() -> &'static Arc<Hub> {
    HUB.get_or_init(|| {
        let (tx, _) = tokio::sync::watch::channel(0);
        let hub = Arc::new(Hub {
            library: Arc::new(Library::open(library::models_root())),
            engine: Engine::new(),
            http: hf::client(),
            jobs: parking_lot::Mutex::new(Vec::new()),
            hardware: parking_lot::RwLock::new(hardware::detect()),
            revision: AtomicU64::new(0),
            changes: tx,
        });
        let weak = Arc::downgrade(&hub);
        hub.engine.set_on_change(move || {
            if let Some(h) = weak.upgrade() {
                h.bump();
            }
        });
        hub
    })
}

impl Hub {
    fn bump(&self) {
        let v = self.revision.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.changes.send(v);
    }

    /// Fires whenever downloads, the library or the engine change.
    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<u64> {
        self.changes.subscribe()
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }

    pub fn http(&self) -> reqwest::Client {
        self.http.clone()
    }

    pub fn hardware(&self) -> hardware::Hardware {
        self.hardware.read().clone()
    }

    pub fn refresh_hardware(&self) {
        *self.hardware.write() = hardware::detect();
        self.bump();
    }

    pub fn installed(&self) -> Vec<InstalledModel> {
        self.library.list()
    }

    pub fn jobs(&self) -> Vec<DownloadJob> {
        self.jobs.lock().iter().map(|j| j.info.lock().clone()).collect()
    }

    pub fn job(&self, key: &str) -> Option<DownloadJob> {
        self.jobs.lock().iter().map(|j| j.info.lock().clone()).find(|j| j.key == key)
    }

    /// Starts a download in the background. Returns the model key.
    pub fn start_download(self: &Arc<Self>, rt: &tokio::runtime::Handle, plan: DownloadPlan) -> String {
        let key = plan.key();
        {
            let mut jobs = self.jobs.lock();
            if jobs.iter().any(|j| j.info.lock().key == key && j.info.lock().active()) {
                return key;
            }
            jobs.retain(|j| j.info.lock().key != key);
            jobs.push(Job {
                info: Arc::new(parking_lot::Mutex::new(DownloadJob {
                    key: key.clone(),
                    repo: plan.repo.clone(),
                    quant: plan.variant.quant.clone(),
                    state: JobState::Queued,
                    done_bytes: 0,
                    total_bytes: plan.total(),
                    speed: 0,
                    current_file: String::new(),
                })),
                cancel: Arc::new(AtomicBool::new(false)),
            });
        }
        let (info, cancel) = {
            let jobs = self.jobs.lock();
            let j = jobs.iter().find(|j| j.info.lock().key == key).unwrap();
            (j.info.clone(), j.cancel.clone())
        };
        self.bump();
        let me = Arc::clone(self);
        let notify_hub = Arc::downgrade(self);
        rt.spawn(async move {
            let notify = move || {
                if let Some(h) = notify_hub.upgrade() {
                    h.bump();
                }
            };
            let res = library::run_download(me.http(), me.library.clone(), plan, info.clone(), cancel.clone(), notify).await;
            if let Err(e) = res {
                let msg = format!("{e:#}");
                info.lock().state = if cancel.load(Ordering::Relaxed) || msg == "cancelled" {
                    JobState::Cancelled
                } else {
                    JobState::Failed(msg)
                };
            }
            info.lock().speed = 0;
            me.bump();
        });
        key
    }

    pub fn cancel_download(&self, key: &str) {
        for j in self.jobs.lock().iter() {
            if j.info.lock().key == key {
                j.cancel.store(true, Ordering::Relaxed);
            }
        }
        self.bump();
    }

    /// Clears finished, failed and cancelled entries from the download list.
    pub fn clear_finished(&self) {
        self.jobs.lock().retain(|j| j.info.lock().active());
        self.bump();
    }

    /// Deletes a model's files (stopping the engine first if it is loaded).
    pub async fn delete(&self, key: &str) -> Result<u64> {
        if self.engine.loaded_key().await.as_deref() == Some(key) {
            self.engine.stop().await;
        }
        self.cancel_download(key);
        let freed = self.library.delete(key)?;
        self.jobs.lock().retain(|j| j.info.lock().key != key);
        self.bump();
        Ok(freed)
    }

    pub fn import(&self, path: &std::path::Path, mmproj: Option<&std::path::Path>) -> Result<InstalledModel> {
        let m = self.library.import(path, mmproj)?;
        self.bump();
        Ok(m)
    }

    /// Makes sure `model_key` is running and returns where to send requests.
    pub async fn endpoint(&self, model_key: &str, settings: &EngineSettings) -> Result<Endpoint> {
        let key = model_key.trim();
        let model = if key.is_empty() || key == "auto" {
            self.library.list().into_iter().next()
        } else {
            self.library.get(key)
        }
        .ok_or_else(|| {
            if self.library.list().is_empty() {
                anyhow!("No built-in model yet. Open Models and download one (Qwen2.5-VL 3B is a good start).")
            } else {
                anyhow!("The model \"{key}\" isn't downloaded. Pick one in Models.")
            }
        })?;
        self.engine.ensure(&model, settings).await
    }
}

/// Settings for the built-in model, stored in the app config.
pub fn engine_settings(gpu_off: bool, context: u32, threads: u32) -> EngineSettings {
    EngineSettings {
        gpu: if gpu_off { engine::GpuMode::Off } else { engine::GpuMode::Auto },
        context,
        threads,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn formats() {
        assert_eq!(super::fmt_bytes(1536 << 20), "1.5 GB");
        assert_eq!(super::fmt_bytes(300 << 20), "300 MB");
        assert_eq!(super::fmt_eta(125), "2 min left");
    }
}

/// Live copy of the built-in model settings from the app config.
static SETTINGS: OnceLock<parking_lot::RwLock<buadive_core::LocalConfig>> = OnceLock::new();

fn settings_cell() -> &'static parking_lot::RwLock<buadive_core::LocalConfig> {
    SETTINGS.get_or_init(|| parking_lot::RwLock::new(buadive_core::LocalConfig::default()))
}

/// Called by the app on start and after every settings change.
pub fn apply_config(cfg: &buadive_core::LocalConfig) {
    *settings_cell().write() = cfg.clone();
}

pub fn settings() -> buadive_core::LocalConfig {
    settings_cell().read().clone()
}

pub fn current_engine_settings() -> EngineSettings {
    let s = settings();
    engine_settings(s.gpu_off, s.context, s.threads)
}
