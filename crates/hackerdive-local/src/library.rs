//! Models on this computer: the library manifest, downloads with resume and SHA-256 checks,
//! imports of existing .gguf files and deletion.

use crate::hf::{self, RemoteFile, Variant};
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InstalledModel {
    /// Stable id used in settings, e.g. `ggml-org/gemma-3-4b-it-GGUF:Q4_K_M`.
    pub key: String,
    pub repo: String,
    pub quant: String,
    pub name: String,
    /// Folder that holds the files (for imports, the folder of the original file).
    pub dir: PathBuf,
    /// Weight files relative to `dir`, split parts in order.
    pub files: Vec<String>,
    #[serde(default)]
    pub mmproj: Option<String>,
    pub size: u64,
    #[serde(default)]
    pub params_b: Option<f32>,
    #[serde(default)]
    pub added_unix: u64,
    /// Imported from elsewhere on disk: deleting forgets it but leaves the file.
    #[serde(default)]
    pub external: bool,
}

impl InstalledModel {
    pub fn model_path(&self) -> PathBuf {
        self.dir.join(&self.files[0])
    }
    pub fn mmproj_path(&self) -> Option<PathBuf> {
        self.mmproj.as_ref().map(|m| self.dir.join(m))
    }
    pub fn vision(&self) -> bool {
        self.mmproj.is_some()
    }
    pub fn display(&self) -> String {
        let short = self.repo.rsplit('/').next().unwrap_or(&self.repo).trim_end_matches("-GGUF").trim_end_matches("-gguf");
        format!("{short} · {}", self.quant)
    }
    pub fn files_present(&self) -> bool {
        self.files.iter().all(|f| self.dir.join(f).is_file())
            && self.mmproj_path().map(|p| p.is_file()).unwrap_or(true)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Manifest {
    #[serde(default)]
    models: Vec<InstalledModel>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum JobState {
    Queued,
    Downloading,
    Verifying,
    Done,
    Failed(String),
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadJob {
    pub key: String,
    pub repo: String,
    pub quant: String,
    pub state: JobState,
    pub done_bytes: u64,
    pub total_bytes: u64,
    /// Bytes per second over the last few seconds.
    pub speed: u64,
    pub current_file: String,
}

impl DownloadJob {
    pub fn active(&self) -> bool {
        matches!(self.state, JobState::Queued | JobState::Downloading | JobState::Verifying)
    }
    pub fn fraction(&self) -> f32 {
        if self.total_bytes == 0 { 0.0 } else { (self.done_bytes as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32 }
    }
    pub fn eta_secs(&self) -> Option<u64> {
        (self.speed > 0 && self.total_bytes > self.done_bytes).then(|| (self.total_bytes - self.done_bytes) / self.speed)
    }
}

pub fn models_root() -> PathBuf {
    if let Some(custom) = std::env::var_os("HACKERDIVE_MODELS_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(custom);
    }
    buadive_core::paths::local_data_root()
        .unwrap_or_else(std::env::temp_dir)
        .join(crate::DATA_FOLDER)
        .join("models")
}

fn manifest_path(root: &Path) -> PathBuf {
    root.join("library.json")
}

pub fn key_for(repo: &str, quant: &str) -> String {
    format!("{repo}:{quant}")
}

fn folder_for(repo: &str) -> String {
    repo.replace('/', "__")
}

pub struct Library {
    root: PathBuf,
    models: parking_lot::RwLock<Vec<InstalledModel>>,
}

impl Library {
    pub fn open(root: PathBuf) -> Self {
        let models = std::fs::read(manifest_path(&root))
            .ok()
            .and_then(|b| serde_json::from_slice::<Manifest>(&b).ok())
            .map(|m| m.models)
            .unwrap_or_default();
        Self { root, models: parking_lot::RwLock::new(models) }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn list(&self) -> Vec<InstalledModel> {
        self.models.read().clone()
    }

    pub fn get(&self, key: &str) -> Option<InstalledModel> {
        let models = self.models.read();
        models
            .iter()
            .find(|m| m.key == key)
            .or_else(|| models.iter().find(|m| m.key.eq_ignore_ascii_case(key) || m.name.eq_ignore_ascii_case(key)))
            .cloned()
    }

    pub fn total_size(&self) -> u64 {
        self.models.read().iter().filter(|m| !m.external).map(|m| m.size).sum()
    }

    fn save(&self) -> Result<()> {
        std::fs::create_dir_all(&self.root)?;
        let data = serde_json::to_vec_pretty(&Manifest { models: self.models.read().clone() })?;
        let tmp = self.root.join("library.json.tmp");
        std::fs::write(&tmp, data)?;
        std::fs::rename(&tmp, manifest_path(&self.root))?;
        Ok(())
    }

    pub fn insert(&self, model: InstalledModel) -> Result<()> {
        {
            let mut models = self.models.write();
            models.retain(|m| m.key != model.key);
            models.push(model);
            models.sort_by(|a, b| b.added_unix.cmp(&a.added_unix));
        }
        self.save()
    }

    /// Removes a model. Downloaded files are deleted; imported files are left where they were.
    pub fn delete(&self, key: &str) -> Result<u64> {
        let model = self.get(key).ok_or_else(|| anyhow!("That model isn't installed."))?;
        let mut freed = 0;
        if !model.external {
            let shared_mmproj = self
                .models
                .read()
                .iter()
                .any(|m| m.key != model.key && m.dir == model.dir && m.mmproj == model.mmproj && model.mmproj.is_some());
            let mut paths: Vec<PathBuf> = model.files.iter().map(|f| model.dir.join(f)).collect();
            if !shared_mmproj {
                paths.extend(model.mmproj_path());
            }
            for p in paths {
                if let Ok(meta) = std::fs::metadata(&p) {
                    freed += meta.len();
                }
                let _ = std::fs::remove_file(&p);
                let _ = std::fs::remove_file(part_path(&p));
            }
            remove_empty_dirs(&model.dir, &self.root);
        }
        self.models.write().retain(|m| m.key != model.key);
        self.save()?;
        Ok(freed)
    }

    /// Adds a .gguf that is already on disk without copying it.
    pub fn import(&self, path: &Path, mmproj: Option<&Path>) -> Result<InstalledModel> {
        let meta = std::fs::metadata(path).with_context(|| format!("Can't open {}", path.display()))?;
        if !path.extension().map(|e| e.eq_ignore_ascii_case("gguf")).unwrap_or(false) {
            return Err(anyhow!("Pick a .gguf file. Other formats need converting first."));
        }
        check_gguf_magic(path)?;
        let dir = path.parent().ok_or_else(|| anyhow!("That file has no folder"))?.to_path_buf();
        let file = path.file_name().unwrap().to_string_lossy().to_string();
        let quant = crate::gguf_name::quant_of(&file).unwrap_or_else(|| "GGUF".into());
        let (stem, _) = crate::gguf_name::split_part(&file);
        let mm = match mmproj {
            Some(m) if m.parent() == Some(dir.as_path()) => Some(m.file_name().unwrap().to_string_lossy().to_string()),
            Some(_) => return Err(anyhow!("Keep the vision file in the same folder as the model.")),
            None => None,
        };
        let model = InstalledModel {
            key: format!("file:{stem}"),
            repo: format!("local/{stem}"),
            quant,
            name: stem.clone(),
            dir,
            files: vec![file],
            mmproj: mm,
            size: meta.len(),
            params_b: crate::gguf_name::params_billion(&stem),
            added_unix: now_unix(),
            external: true,
        };
        self.insert(model.clone())?;
        Ok(model)
    }
}

fn remove_empty_dirs(dir: &Path, root: &Path) {
    let mut cur = Some(dir.to_path_buf());
    while let Some(d) = cur {
        if d == root || !d.starts_with(root) {
            break;
        }
        if std::fs::remove_dir(&d).is_err() {
            break;
        }
        cur = d.parent().map(Path::to_path_buf);
    }
}

fn part_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

pub fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn check_gguf_magic(path: &Path) -> Result<()> {
    let mut f = std::fs::File::open(path)?;
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).context("File is too short to be a model")?;
    if &magic != b"GGUF" {
        return Err(anyhow!("{} isn't a GGUF model file.", path.display()));
    }
    Ok(())
}

fn sha256_file(path: &Path, cancel: &AtomicBool) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 4 << 20];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(anyhow!("cancelled"));
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Free bytes on the drive that holds `path`, if the OS tells us.
pub fn free_space(path: &Path) -> Option<u64> {
    let mut probe = path.to_path_buf();
    while !probe.exists() {
        probe = probe.parent()?.to_path_buf();
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let wide: Vec<u16> = probe.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut free = 0u64;
        unsafe {
            if GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), None, None).is_ok() {
                return Some(free);
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        let out = std::process::Command::new("df").arg("-k").arg(&probe).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let line = text.lines().nth(1)?;
        line.split_whitespace().nth(3)?.parse::<u64>().ok().map(|kb| kb * 1024)
    }
}

/// Everything one download needs, so it can run on its own task.
pub struct DownloadPlan {
    pub repo: String,
    pub variant: Variant,
    pub mmproj: Option<RemoteFile>,
    pub params_b: Option<f32>,
    pub token: String,
}

impl DownloadPlan {
    pub fn key(&self) -> String {
        key_for(&self.repo, &self.variant.quant)
    }
    pub fn files(&self) -> Vec<RemoteFile> {
        let mut f = self.variant.parts.clone();
        f.extend(self.mmproj.clone());
        f
    }
    pub fn total(&self) -> u64 {
        self.files().iter().map(|f| f.size).sum()
    }
}

/// Runs one download from start to finish, updating `job` as it goes.
pub async fn run_download(
    http: reqwest::Client,
    library: Arc<Library>,
    plan: DownloadPlan,
    job: Arc<parking_lot::Mutex<DownloadJob>>,
    cancel: Arc<AtomicBool>,
    notify: impl Fn() + Send + Sync + 'static,
) -> Result<InstalledModel> {
    let dir = library.root().join(folder_for(&plan.repo));
    std::fs::create_dir_all(&dir).with_context(|| format!("Can't create {}", dir.display()))?;
    let total = plan.total();
    let already: u64 = plan
        .files()
        .iter()
        .map(|f| {
            let p = dir.join(&f.path);
            std::fs::metadata(&p).map(|m| m.len()).ok().filter(|l| *l == f.size)
                .or_else(|| std::fs::metadata(part_path(&p)).map(|m| m.len()).ok())
                .unwrap_or(0)
        })
        .sum();
    if let Some(free) = free_space(&dir) {
        let need = total.saturating_sub(already);
        if free < need + (512 << 20) {
            return Err(anyhow!(
                "Not enough disk space: this needs {} and the drive has {} free.",
                crate::fmt_bytes(need),
                crate::fmt_bytes(free)
            ));
        }
    }
    {
        let mut j = job.lock();
        j.total_bytes = total;
        j.done_bytes = already;
        j.state = JobState::Downloading;
    }
    notify();

    let mut done_before = 0u64;
    for file in plan.files() {
        if cancel.load(Ordering::Relaxed) {
            return Err(anyhow!("cancelled"));
        }
        let target = dir.join(&file.path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let complete = std::fs::metadata(&target).map(|m| m.len() == file.size).unwrap_or(false);
        if !complete {
            job.lock().current_file = file.path.clone();
            download_one(&http, &plan, &file, &target, done_before, &job, &cancel, &notify).await?;
        }
        if let Some(expected) = &file.sha256 {
            {
                let mut j = job.lock();
                j.state = JobState::Verifying;
                j.current_file = file.path.clone();
            }
            notify();
            let path = target.clone();
            let c = cancel.clone();
            let got = tokio::task::spawn_blocking(move || sha256_file(&path, &c)).await??;
            if !got.eq_ignore_ascii_case(expected) {
                let _ = std::fs::remove_file(&target);
                return Err(anyhow!("{} failed its safety check (SHA-256 mismatch) and was removed. Try again.", file.path));
            }
            job.lock().state = JobState::Downloading;
        } else {
            check_gguf_magic(&target)?;
        }
        done_before += file.size;
        job.lock().done_bytes = done_before;
        notify();
    }

    let model = InstalledModel {
        key: plan.key(),
        repo: plan.repo.clone(),
        quant: plan.variant.quant.clone(),
        name: plan.variant.name.clone(),
        dir,
        files: plan.variant.parts.iter().map(|p| p.path.clone()).collect(),
        mmproj: plan.mmproj.as_ref().map(|m| m.path.clone()),
        size: total,
        params_b: plan.params_b,
        added_unix: now_unix(),
        external: false,
    };
    library.insert(model.clone())?;
    job.lock().state = JobState::Done;
    notify();
    Ok(model)
}

#[allow(clippy::too_many_arguments)]
async fn download_one(
    http: &reqwest::Client,
    plan: &DownloadPlan,
    file: &RemoteFile,
    target: &Path,
    done_before: u64,
    job: &Arc<parking_lot::Mutex<DownloadJob>>,
    cancel: &Arc<AtomicBool>,
    notify: &(impl Fn() + Send + Sync),
) -> Result<()> {
    let part = part_path(target);
    let mut attempt = 0;
    loop {
        attempt += 1;
        let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        let mut req = http.get(hf::resolve_url(&plan.repo, &file.path));
        if !plan.token.trim().is_empty() {
            req = req.bearer_auth(plan.token.trim());
        }
        if have > 0 && have < file.size {
            req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
        }
        let result: Result<()> = async {
            let mut resp = req.send().await.context("Connection to Hugging Face failed")?;
            let status = resp.status().as_u16();
            if status == 401 || status == 403 {
                return Err(anyhow!("Hugging Face refused the download. This model may need you to accept its terms and add a token."));
            }
            if status == 416 && have == file.size {
                return Ok(());
            }
            if !(200..300).contains(&status) {
                return Err(anyhow!("Hugging Face answered {status} for {}", file.path));
            }
            let resume = status == 206;
            let mut out = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .append(resume)
                .truncate(!resume)
                .open(&part)?;
            let mut written = if resume { have } else { 0 };
            let mut window_start = Instant::now();
            let mut window_bytes = 0u64;
            let mut last_notify = Instant::now();
            while let Some(chunk) = resp.chunk().await.context("Download interrupted")? {
                if cancel.load(Ordering::Relaxed) {
                    return Err(anyhow!("cancelled"));
                }
                out.write_all(&chunk)?;
                written += chunk.len() as u64;
                window_bytes += chunk.len() as u64;
                if last_notify.elapsed() >= Duration::from_millis(250) {
                    let secs = window_start.elapsed().as_secs_f64().max(0.001);
                    let mut j = job.lock();
                    j.done_bytes = done_before + written;
                    if secs >= 1.0 {
                        j.speed = (window_bytes as f64 / secs) as u64;
                        window_start = Instant::now();
                        window_bytes = 0;
                    }
                    drop(j);
                    last_notify = Instant::now();
                    notify();
                }
            }
            out.flush()?;
            drop(out);
            if written != file.size {
                return Err(anyhow!("Download of {} stopped early ({} of {}).", file.path, written, file.size));
            }
            Ok(())
        }
        .await;
        match result {
            Ok(()) => {
                std::fs::rename(&part, target)?;
                return Ok(());
            }
            Err(e) if e.to_string() == "cancelled" => return Err(e),
            Err(e) if attempt < 5 && !e.to_string().contains("refused") => {
                tracing::warn!("download retry {attempt} for {}: {e:#}", file.path);
                tokio::time::sleep(Duration::from_secs(2 * attempt)).await;
            }
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_and_delete_keeps_external_file() {
        let tmp = std::env::temp_dir().join(format!("hd-lib-{}", now_unix_nanos()));
        std::fs::create_dir_all(&tmp).unwrap();
        let model = tmp.join("Tiny-1B-Q4_K_M.gguf");
        std::fs::write(&model, b"GGUF\x03\x00\x00\x00rest").unwrap();
        let lib = Library::open(tmp.join("lib"));
        let m = lib.import(&model, None).unwrap();
        assert_eq!(m.quant, "Q4_K_M");
        assert_eq!(m.params_b, Some(1.0));
        assert!(Library::open(tmp.join("lib")).get(&m.key).is_some());
        lib.delete(&m.key).unwrap();
        assert!(model.is_file());
        assert!(lib.list().is_empty());
        let bad = tmp.join("bad.gguf");
        std::fs::write(&bad, b"NOPE").unwrap();
        assert!(lib.import(&bad, None).is_err());
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn delete_removes_downloaded_files() {
        let tmp = std::env::temp_dir().join(format!("hd-del-{}", now_unix_nanos()));
        let lib = Library::open(tmp.clone());
        let dir = tmp.join("a__b");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("m.gguf"), b"GGUF1234").unwrap();
        std::fs::write(dir.join("mmproj.gguf"), b"GGUF12").unwrap();
        lib.insert(InstalledModel {
            key: "a/b:Q4_K_M".into(),
            repo: "a/b".into(),
            quant: "Q4_K_M".into(),
            name: "m".into(),
            dir: dir.clone(),
            files: vec!["m.gguf".into()],
            mmproj: Some("mmproj.gguf".into()),
            size: 14,
            params_b: None,
            added_unix: 1,
            external: false,
        })
        .unwrap();
        assert_eq!(lib.delete("a/b:Q4_K_M").unwrap(), 14);
        assert!(!dir.exists());
        std::fs::remove_dir_all(&tmp).ok();
    }

    fn now_unix_nanos() -> u128 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    }
}
