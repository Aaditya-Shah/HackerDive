//! The on-device engine: a bundled llama.cpp server that Hacker Dive starts, stops and talks to
//! over an OpenAI-compatible API on 127.0.0.1 with a random port and a random key.
//! Nobody installs anything: the engine ships inside the app folder.

use crate::library::InstalledModel;
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum GpuMode {
    /// Use the GPU when one is found, otherwise the CPU.
    #[default]
    Auto,
    /// Processor only.
    Off,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineSettings {
    pub gpu: GpuMode,
    /// 0 = let the engine pick the largest context that fits (at least 8K).
    pub context: u32,
    /// 0 = automatic.
    pub threads: u32,
}

impl Default for EngineSettings {
    fn default() -> Self {
        Self { gpu: GpuMode::Auto, context: 0, threads: 0 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum EngineState {
    Stopped,
    Starting { model: String, since_unix: u64 },
    Ready { model: String, port: u16 },
    Failed { model: String, message: String },
}

impl EngineState {
    pub fn label(&self) -> String {
        match self {
            EngineState::Stopped => "Engine idle".into(),
            EngineState::Starting { .. } => "Loading model…".into(),
            EngineState::Ready { .. } => "Model loaded and ready".into(),
            EngineState::Failed { message, .. } => format!("Engine error: {message}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Endpoint {
    pub base_url: String,
    pub api_key: String,
    pub vision: bool,
    pub model_key: String,
}

struct Running {
    child: Child,
    key: String,
    port: u16,
    api_key: String,
    vision: bool,
    settings: EngineSettings,
    #[cfg(windows)]
    _job: job::KillOnClose,
}

pub struct Engine {
    running: tokio::sync::Mutex<Option<Running>>,
    state: parking_lot::RwLock<EngineState>,
    on_change: parking_lot::RwLock<Option<Box<dyn Fn() + Send + Sync>>>,
}

pub const ENGINE_EXE: &str = if cfg!(windows) { "hd-engine.exe" } else { "hd-engine" };

/// Where the bundled engine lives: `<app folder>/engine/hd-engine(.exe)`.
pub fn engine_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("HACKERDIVE_ENGINE").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let candidates = [
        dir.join("engine").join(ENGINE_EXE),
        dir.join(ENGINE_EXE),
        // macOS app bundle: Contents/MacOS/hackerdive → Contents/Resources/engine
        dir.join("..").join("Resources").join("engine").join(ENGINE_EXE),
    ];
    if let Some(p) = candidates.into_iter().find(|p| p.is_file()) {
        return Some(p);
    }
    // A llama.cpp install from a package manager also works (e.g. `brew install llama.cpp`).
    which("llama-server")
}

fn which(name: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths).map(|d| d.join(&exe)).find(|p| p.is_file()))
}

pub fn log_path() -> PathBuf {
    crate::library::models_root().parent().map(|p| p.to_path_buf()).unwrap_or_else(std::env::temp_dir).join("engine.log")
}

fn random_key() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::from("hd-");
    for _ in 0..4 {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

fn free_port() -> Result<u16> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").context("No free local port")?;
    Ok(l.local_addr()?.port())
}

/// Command-line arguments for llama-server.
pub fn engine_args(model: &InstalledModel, port: u16, api_key: &str, s: &EngineSettings) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "-m".into(),
        model.model_path().to_string_lossy().into_owned(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
        "--api-key".into(),
        api_key.into(),
        "--jinja".into(),
        "--no-webui".into(),
        "-np".into(),
        "1".into(),
        "--fit".into(),
        "on".into(),
        "--fit-ctx".into(),
        "8192".into(),
        "--offline".into(),
    ];
    if let Some(mm) = model.mmproj_path() {
        a.push("--mmproj".into());
        a.push(mm.to_string_lossy().into_owned());
    }
    // 8K is plenty for one screen of controls plus two turns, keeps the cache small enough to
    // stay on the GPU, and keeps prompt reading fast on a CPU.
    a.push("-c".into());
    a.push(if s.context > 0 { s.context } else { 8192 }.to_string());
    a.push("--cache-reuse".into());
    a.push("256".into());
    if s.threads > 0 {
        a.push("-t".into());
        a.push(s.threads.to_string());
    }
    if s.gpu == GpuMode::Off {
        a.push("--device".into());
        a.push("none".into());
    }
    a
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    pub fn new() -> Self {
        Self {
            running: tokio::sync::Mutex::new(None),
            state: parking_lot::RwLock::new(EngineState::Stopped),
            on_change: parking_lot::RwLock::new(None),
        }
    }

    pub fn set_on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        *self.on_change.write() = Some(Box::new(f));
    }

    fn set_state(&self, s: EngineState) {
        *self.state.write() = s;
        if let Some(f) = self.on_change.read().as_ref() {
            f();
        }
    }

    pub fn state(&self) -> EngineState {
        self.state.read().clone()
    }

    /// Starts the engine with `model` (or reuses it if already loaded) and returns its address.
    pub async fn ensure(&self, model: &InstalledModel, settings: &EngineSettings) -> Result<Endpoint> {
        let mut guard = self.running.lock().await;
        if let Some(r) = guard.as_mut() {
            let alive = matches!(r.child.try_wait(), Ok(None));
            if alive && r.key == model.key && &r.settings == settings {
                return Ok(Endpoint {
                    base_url: format!("http://127.0.0.1:{}/v1", r.port),
                    api_key: r.api_key.clone(),
                    vision: r.vision,
                    model_key: r.key.clone(),
                });
            }
        }
        if let Some(mut old) = guard.take() {
            let _ = old.child.kill();
            let _ = old.child.wait();
        }
        if !model.files_present() {
            let msg = "Model files are missing. Download the model again in Models.".to_string();
            self.set_state(EngineState::Failed { model: model.key.clone(), message: msg.clone() });
            return Err(anyhow!(msg));
        }
        let exe = engine_path().ok_or_else(|| {
            let msg = "The built-in engine is missing from the app folder. Reinstall Hacker Dive.".to_string();
            self.set_state(EngineState::Failed { model: model.key.clone(), message: msg.clone() });
            anyhow!(msg)
        })?;
        self.set_state(EngineState::Starting { model: model.key.clone(), since_unix: crate::library::now_unix() });
        let port = free_port()?;
        let api_key = random_key();
        let args = engine_args(model, port, &api_key, settings);
        let log = log_path();
        if let Some(p) = log.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let log_file = std::fs::File::create(&log).with_context(|| format!("Can't write {}", log.display()))?;
        let mut cmd = Command::new(&exe);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(log_file.try_clone()?)
            .stderr(log_file)
            .env("LLAMA_ARG_HOST", "127.0.0.1");
        if let Some(dir) = exe.parent() {
            cmd.current_dir(dir);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
            let _ = BELOW_NORMAL_PRIORITY_CLASS;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let msg = format!("Couldn't start the engine: {e}");
                self.set_state(EngineState::Failed { model: model.key.clone(), message: msg.clone() });
                return Err(anyhow!(msg));
            }
        };
        #[cfg(windows)]
        let job = job::KillOnClose::attach(&child);
        let mut running = Running {
            child,
            key: model.key.clone(),
            port,
            api_key: api_key.clone(),
            vision: model.vision(),
            settings: settings.clone(),
            #[cfg(windows)]
            _job: job,
        };

        // Wait until the model is loaded. Large models on slow disks can take minutes.
        let http = reqwest::Client::builder().timeout(Duration::from_secs(5)).build()?;
        let started = Instant::now();
        let health = format!("http://127.0.0.1:{port}/health");
        loop {
            if let Ok(Some(status)) = running.child.try_wait() {
                let msg = explain_failure(&tail(&log, 40), status.code());
                self.set_state(EngineState::Failed { model: model.key.clone(), message: msg.clone() });
                return Err(anyhow!(msg));
            }
            if let Ok(resp) = http.get(&health).send().await {
                if resp.status().is_success() {
                    break;
                }
            }
            if started.elapsed() > Duration::from_secs(15 * 60) {
                let _ = running.child.kill();
                let msg = "The model took more than 15 minutes to load.".to_string();
                self.set_state(EngineState::Failed { model: model.key.clone(), message: msg.clone() });
                return Err(anyhow!(msg));
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        tracing::info!("local engine ready on port {port} with {} in {:?}", model.key, started.elapsed());
        self.set_state(EngineState::Ready { model: model.key.clone(), port });
        let endpoint = Endpoint {
            base_url: format!("http://127.0.0.1:{port}/v1"),
            api_key,
            vision: model.vision(),
            model_key: model.key.clone(),
        };
        *guard = Some(running);
        Ok(endpoint)
    }

    /// Stops the engine and frees its memory.
    pub async fn stop(&self) {
        if let Some(mut r) = self.running.lock().await.take() {
            let _ = r.child.kill();
            let _ = r.child.wait();
        }
        self.set_state(EngineState::Stopped);
    }

    /// Synchronous stop for app exit paths.
    pub fn stop_blocking(&self) {
        if let Ok(mut g) = self.running.try_lock() {
            if let Some(mut r) = g.take() {
                let _ = r.child.kill();
                let _ = r.child.wait();
            }
        }
    }

    pub async fn loaded_key(&self) -> Option<String> {
        self.running.lock().await.as_ref().map(|r| r.key.clone())
    }
}

fn tail(path: &PathBuf, lines: usize) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Turns the engine's last log lines into a plain sentence.
pub fn explain_failure(log_tail: &str, code: Option<i32>) -> String {
    let l = log_tail.to_ascii_lowercase();
    if l.contains("out of memory") || l.contains("failed to allocate") || l.contains("unable to allocate") || l.contains("cudamalloc failed") {
        return "Not enough memory to load this model. Pick a smaller quantization or close other apps.".into();
    }
    if l.contains("unknown model architecture") || l.contains("unknown architecture") {
        return "This engine version doesn't support that model's architecture yet. Try another model or update Hacker Dive.".into();
    }
    if l.contains("failed to load model") || l.contains("invalid magic") || l.contains("gguf_init") {
        return "The model file couldn't be read. It may be damaged: delete and download it again.".into();
    }
    if l.contains("address already in use") || l.contains("couldn't bind") {
        return "The engine couldn't open its local port. Try again.".into();
    }
    if l.contains("mmproj") && l.contains("fail") {
        return "The vision file doesn't match this model. Download the model again.".into();
    }
    let last = log_tail.lines().rev().find(|x| !x.trim().is_empty()).unwrap_or("").trim();
    match code {
        Some(c) => format!("The engine stopped (code {c}). {}", last.chars().take(160).collect::<String>()),
        None => format!("The engine stopped. {}", last.chars().take(160).collect::<String>()),
    }
}

#[cfg(windows)]
mod job {
    //! A Windows job object that kills the engine if Hacker Dive exits or crashes.
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    pub struct KillOnClose(HANDLE);
    unsafe impl Send for KillOnClose {}
    unsafe impl Sync for KillOnClose {}

    impl KillOnClose {
        pub fn attach(child: &std::process::Child) -> Self {
            unsafe {
                let job = CreateJobObjectW(None, None).unwrap_or_default();
                if !job.is_invalid() {
                    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                    let _ = SetInformationJobObject(
                        job,
                        JobObjectExtendedLimitInformation,
                        &info as *const _ as *const core::ffi::c_void,
                        std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                    );
                    let _ = AssignProcessToJobObject(job, HANDLE(child.as_raw_handle() as _));
                }
                KillOnClose(job)
            }
        }
    }

    impl Drop for KillOnClose {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(mm: bool) -> InstalledModel {
        InstalledModel {
            key: "a/b:Q4_K_M".into(),
            repo: "a/b".into(),
            quant: "Q4_K_M".into(),
            name: "b".into(),
            dir: PathBuf::from("/models/a__b"),
            files: vec!["b-Q4_K_M.gguf".into()],
            mmproj: mm.then(|| "mmproj-f16.gguf".to_string()),
            size: 1,
            params_b: Some(3.0),
            added_unix: 0,
            external: false,
        }
    }

    #[test]
    fn args_include_vision_and_cpu_mode() {
        let s = EngineSettings { gpu: GpuMode::Off, context: 16384, threads: 6 };
        let a = engine_args(&model(true), 4567, "k", &s);
        let joined = a.join(" ");
        assert!(joined.contains("--mmproj"));
        assert!(joined.contains("--device none"));
        assert!(joined.contains("-c 16384"));
        assert!(joined.contains("--port 4567"));
        assert!(joined.contains("--host 127.0.0.1"));
        let b = engine_args(&model(false), 1, "k", &EngineSettings::default()).join(" ");
        assert!(!b.contains("--mmproj") && !b.contains("--device") && b.contains(" -c 8192"));
    }

    #[test]
    fn explains_oom() {
        assert!(explain_failure("ggml_backend_cuda_buffer_type_alloc_buffer: out of memory", Some(1)).contains("Not enough memory"));
        assert!(explain_failure("llama_model_load: error loading model: unknown model architecture: 'xyz'", Some(1)).contains("architecture"));
    }
}
