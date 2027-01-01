//! One set of plain-text operations behind both the `hackerdive` command line and the MCP
//! server, so an AI agent gets the same answers either way. Deleting a model or skill asks
//! for the in-app Allow when it comes from MCP; everything else here changes only settings
//! and files of Hacker Dive itself.

use anyhow::{anyhow, Context, Result};
use buadive_core::{AppConfig, ProviderKind};
use hackerdive_local::library::DownloadPlan;
use hackerdive_local::{fmt_bytes, hf, hub};
use std::fmt::Write as _;
use std::time::Duration;

fn cfg() -> AppConfig {
    let c = AppConfig::load();
    hackerdive_local::apply_config(&c.local);
    c
}

/// Ask the person at the PC before an agent deletes something. `from_agent` is false for the
/// command line, where the person typed the command themselves.
pub async fn allowed(from_agent: bool, action: &str, target: &str) -> bool {
    if !from_agent {
        return true;
    }
    let req = crate::confirm::ConfirmRequest { action: action.into(), target: target.into(), detail: "Asked by an AI agent through Hacker Dive's MCP server.".into() };
    tokio::task::spawn_blocking(move || crate::confirm::request_human_confirmation(&req))
        .await
        .map(|o| o != crate::confirm::ConfirmOutcome::Denied)
        .unwrap_or(false)
}

// ---------- models ----------

pub fn models_list() -> String {
    let c = cfg();
    let hw = hub().hardware();
    let mut s = format!("This PC: {}\nActive: {} / {}\n", hw.summary(), c.provider.id(), c.model);
    let list = hub().installed();
    if list.is_empty() {
        let _ = writeln!(s, "No models downloaded. Starter for this PC: {}", hackerdive_local::catalog::starter_for(&hw).repo);
    }
    for m in list {
        let _ = writeln!(s, "{}  {}  {}", m.key, fmt_bytes(m.size), if m.vision() { "vision" } else { "text" });
    }
    s
}

pub async fn models_search(query: &str) -> Result<String> {
    let c = cfg();
    let mut s = String::new();
    for h in hf::search(&hub().http(), query, true, &c.local.hf_token).await? {
        let _ = writeln!(s, "{}  {} downloads{}", h.id, h.downloads, if h.looks_vision() { "  vision" } else { "" });
    }
    if s.is_empty() {
        s = "No GGUF models matched.".into();
    }
    Ok(s)
}

pub fn models_picks() -> String {
    let mut s = String::from("Screen agents:\n");
    for p in hackerdive_local::catalog::SCREEN_AGENTS {
        let _ = writeln!(s, "  {}  {}", p.repo, p.title);
    }
    s.push_str("Suggested:\n");
    for p in hackerdive_local::catalog::PICKS {
        let _ = writeln!(s, "  {}  {}{}", p.repo, p.title, if p.vision { " (vision)" } else { "" });
    }
    s
}

/// Download `owner/repo` (best fitting build) or `owner/repo:QUANT`. Returns the model key.
pub async fn models_pull(reference: &str, progress: impl Fn(String)) -> Result<String> {
    let c = cfg();
    let hw = hub().hardware();
    let (repo, quant) = hf::parse_repo_ref(reference).ok_or_else(|| anyhow!("Use owner/repo or owner/repo:QUANT"))?;
    let files = hf::repo_files(&hub().http(), &repo, &c.local.hf_token).await?;
    let variant = match &quant {
        Some(q) => files.variants.iter().find(|v| v.quant.eq_ignore_ascii_case(q)).cloned(),
        None => hf::recommend(&files, &hw).cloned(),
    }
    .ok_or_else(|| anyhow!("No ready-to-run GGUF build in {repo}. Search for \"{} GGUF\".", repo.rsplit('/').next().unwrap_or(&repo)))?;
    let plan = DownloadPlan { repo: repo.clone(), variant, mmproj: files.best_mmproj().cloned(), params_b: files.params_b, token: c.local.hf_token.clone() };
    let key = hub().start_download(&tokio::runtime::Handle::current(), plan);
    loop {
        tokio::time::sleep(Duration::from_millis(700)).await;
        let Some(j) = hub().job(&key) else { break };
        progress(format!("{:.1}%  {} of {}", j.fraction() * 100.0, fmt_bytes(j.done_bytes), fmt_bytes(j.total_bytes)));
        match j.state {
            hackerdive_local::library::JobState::Done => break,
            hackerdive_local::library::JobState::Failed(m) => return Err(anyhow!(m)),
            hackerdive_local::library::JobState::Cancelled => return Err(anyhow!("Download cancelled")),
            _ => {}
        }
    }
    Ok(key)
}

pub async fn models_rm(key: &str, from_agent: bool) -> Result<String> {
    anyhow::ensure!(allowed(from_agent, "Delete model", key).await, "The person at the PC said no.");
    let freed = hub().delete(key).await?;
    Ok(format!("Deleted {key} ({} freed)", fmt_bytes(freed)))
}

pub fn models_use(key: &str) -> Result<String> {
    let mut c = cfg();
    let key = key.trim();
    anyhow::ensure!(key == "auto" || hub().installed().iter().any(|m| m.key == key), "{key} isn't downloaded. See models list.");
    c.provider = ProviderKind::Local;
    c.model = key.to_string();
    c.local.no_model = false;
    c.save()?;
    Ok(format!("Built-in model set to {key}. The app picks it up on its next task."))
}

// ---------- skills ----------

fn find_skill(name: &str) -> Option<hackerdive_local::skills::Skill> {
    let n = name.trim().to_lowercase();
    hackerdive_local::skills::list().into_iter().find(|s| s.name.to_lowercase() == n || s.path.file_stem().is_some_and(|f| f.to_string_lossy().to_lowercase() == n))
}

pub fn skills_list() -> String {
    let list = hackerdive_local::skills::list();
    if list.is_empty() {
        return format!("No skills yet. Folder: {}", hackerdive_local::skills::root().display());
    }
    let mut s = String::new();
    for k in list {
        let _ = writeln!(s, "{}  [{}]  {}", k.name, k.keywords.join(", "), if k.source.is_empty() { "written by you" } else { &k.source });
    }
    s
}

pub fn skill_show(name: &str) -> Result<String> {
    let k = find_skill(name).ok_or_else(|| anyhow!("No skill named {name}"))?;
    Ok(std::fs::read_to_string(&k.path)?)
}

pub fn skill_add(name: &str, keywords: &[String], body: &str) -> Result<String> {
    anyhow::ensure!(!name.trim().is_empty() && !body.trim().is_empty(), "A skill needs a name and some steps");
    let p = hackerdive_local::skills::save(name, keywords, "added by an AI agent or the command line", body)?;
    Ok(format!("Saved {}", p.display()))
}

pub async fn skill_rm(name: &str, from_agent: bool) -> Result<String> {
    let k = find_skill(name).ok_or_else(|| anyhow!("No skill named {name}"))?;
    anyhow::ensure!(allowed(from_agent, "Delete skill", &k.name).await, "The person at the PC said no.");
    hackerdive_local::skills::delete(&k.path)?;
    Ok(format!("Deleted skill {}", k.name))
}

pub async fn skill_learn(topic: &str) -> Result<String> {
    let c = cfg();
    let providers = buadive_providers::ProviderEngine::new();
    let p = buadive_agent::learn_skill(&providers, &c, topic).await;
    providers.shutdown_all().await;
    Ok(format!("Learned {topic}: {}", p?.display()))
}

// ---------- training ----------

pub fn train_status() -> String {
    format!(
        "Examples: {}\nDataset: {}\nTrainer: {}\nBase model: {}",
        hackerdive_local::training::count(),
        hackerdive_local::training::dataset_path().display(),
        train_dir().join("hd_train.py").display(),
        hackerdive_local::training::DEFAULT_BASE
    )
}

pub fn train_add(goal: &str, steps: &[String]) -> Result<String> {
    hackerdive_local::training::add_example(goal, steps, "agent")?;
    Ok(format!("Added. {} examples now.", hackerdive_local::training::count()))
}

pub fn train_dir() -> std::path::PathBuf {
    std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("train"))).unwrap_or_else(|| "train".into())
}

/// The exact command that trains on this PC, for a person or agent to run in a terminal.
pub fn train_command(name: &str) -> String {
    let quant = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("engine").join("llama-quantize.exe"))).unwrap_or_default();
    let out = hackerdive_local::training::root().join("out");
    let merged = out.join(format!("{name}-merged"));
    let base = if merged.join("config.json").is_file() { format!(" --base \"{}\"", merged.display()) } else { String::new() };
    format!(
        "python \"{}\" --data \"{}\" --name {name} --out \"{}\" --quantize-exe \"{}\"{base}",
        train_dir().join("hd_train.py").display(),
        hackerdive_local::training::dataset_path().display(),
        out.display(),
        quant.display()
    )
}

/// Train on this PC with Python, printing the trainer's output, then add the model.
pub fn train_run(name: &str) -> Result<String> {
    let cmdline = train_command(name);
    let py = ["py", "python", "python3"]
        .into_iter()
        .find(|p| std::process::Command::new(p).arg("--version").output().map(|o| o.status.success()).unwrap_or(false))
        .ok_or_else(|| anyhow!("Python isn't installed. Install Python 3.10+, then: pip install -r \"{}\"", train_dir().join("requirements.txt").display()))?;
    let args: Vec<String> = shell_words(&cmdline).into_iter().skip(1).collect();
    let out = std::process::Command::new(py).args(&args).env("PYTHONUNBUFFERED", "1").stderr(std::process::Stdio::inherit()).output().context("Couldn't start the trainer")?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    print!("{text}");
    anyhow::ensure!(out.status.success(), "Training stopped with an error (see above).");
    let model = text.lines().rev().find_map(|l| l.split_once("DONE ").map(|(_, p)| p.trim().to_string())).ok_or_else(|| anyhow!("The trainer didn't report a model file"))?;
    let m = hub().import(std::path::Path::new(&model), None)?;
    Ok(format!("Trained and added {}. Use it with: hackerdive models use \"{}\"", model, m.key))
}

fn shell_words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for ch in s.chars() {
        match ch {
            '"' => quoted = !quoted,
            ' ' if !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

// ---------- settings ----------

pub fn settings_show() -> String {
    let c = cfg();
    format!(
        "provider: {}\nmodel: {}\nthinking: {}\nlive_watch: {}\nhelpers: {}\nhelper_timeout_secs: {}\ntalk_back: {}\nrun_without_model: {}\nconfirm_dialogs: {}",
        c.provider.id(),
        c.model,
        if c.local.no_thinking { "off" } else { "on" },
        if c.local.live_watch { "on" } else { "off" },
        c.local.fallback.iter().map(|p| p.id()).collect::<Vec<_>>().join(","),
        if c.local.fallback_timeout_secs == 0 { 60 } else { c.local.fallback_timeout_secs },
        if c.voice.feedback_mode == buadive_core::VoiceFeedbackMode::Silent { "off" } else { "on" },
        if c.local.no_model { "on" } else { "off" },
        if c.confirm_dialog_enabled { "on" } else { "off" },
    )
}

fn on_off(v: &str) -> Result<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => Ok(true),
        "off" | "false" | "no" | "0" => Ok(false),
        o => Err(anyhow!("Use on or off, not {o}")),
    }
}

/// Change one setting. Confirm dialogs can't be switched off from here, so an agent can't
/// remove the person's Allow step.
pub fn settings_set(key: &str, value: &str) -> Result<String> {
    let mut c = cfg();
    match key.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "thinking" => c.local.no_thinking = !on_off(value)?,
        "talk_back" => {
            c.voice.feedback_mode = if on_off(value)? { buadive_core::VoiceFeedbackMode::Brief } else { buadive_core::VoiceFeedbackMode::Silent }
        }
        "run_without_model" => c.local.no_model = on_off(value)?,
        "live_watch" => c.local.live_watch = on_off(value)?,
        "helpers" => {
            let mut list = Vec::new();
            for id in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let k = ProviderKind::from_id(id).ok_or_else(|| anyhow!("Unknown provider {id}"))?;
                anyhow::ensure!(!k.is_local(), "The built-in model can't be its own helper");
                list.push(k);
            }
            c.local.fallback = list;
        }
        "helper_timeout_secs" => c.local.fallback_timeout_secs = value.trim().parse().context("Use a number of seconds")?,
        "provider" => c.provider = ProviderKind::from_id(value).ok_or_else(|| anyhow!("Unknown provider {value}"))?,
        "model" => c.model = value.trim().to_string(),
        "confirm_dialogs" => anyhow::bail!("Confirm dialogs can only be changed in the app by the person at the PC."),
        other => anyhow::bail!("Unknown setting {other}. Settings: thinking, live_watch, talk_back, run_without_model, helpers, helper_timeout_secs, provider, model"),
    }
    c.save()?;
    Ok(format!("{key} = {value}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn splits_quoted_args() {
        assert_eq!(super::shell_words(r#"python "C:\a b\x.py" --name My"#), vec!["python", r"C:\a b\x.py", "--name", "My"]);
    }
}

// ---------- tasks (MCP) ----------

use buadive_agent::AgentHarness;
use std::sync::{Arc, Mutex, OnceLock};

static HARNESS: OnceLock<Arc<AgentHarness>> = OnceLock::new();
static LAST: Mutex<Option<(bool, String, String)>> = Mutex::new(None);

fn harness() -> Result<Arc<AgentHarness>> {
    if let Some(h) = HARNESS.get() {
        return Ok(h.clone());
    }
    let uia = buadive_uia::UiaEngine::start()?;
    let exec = buadive_agent::ToolExecutor::new(uia, None, buadive_cursor::AppCatalog::new_indexed());
    let h = AgentHarness::new(buadive_providers::ProviderEngine::new(), exec, buadive_core::TraceStore::new(), buadive_core::SteeringHub::new())
        .with_confirm_handler(|action, target, detail| {
            // Consequential steps still need the person's Allow, whoever started the task.
            !AppConfig::load().confirm_dialog_enabled
                || crate::confirm::request_human_confirmation(&crate::confirm::ConfirmRequest {
                    action: action.to_string(),
                    target: target.to_string(),
                    detail: detail.to_string(),
                }) != crate::confirm::ConfirmOutcome::Denied
        });
    let h = Arc::new(h);
    let _ = HARNESS.set(h.clone());
    Ok(HARNESS.get().cloned().unwrap_or(h))
}

/// Start a desktop task (big goals become chains on their own). With `wait`, return the
/// result; otherwise return at once and let the agent poll `task_status`.
pub async fn task_run(goal: &str, wait: bool) -> Result<String> {
    let h = harness()?;
    anyhow::ensure!(!h.status().running, "A task is already running. Check task_status or call task_stop.");
    let c = cfg();
    let goal = goal.trim().to_string();
    anyhow::ensure!(!goal.is_empty(), "Say what to do");
    *LAST.lock().unwrap() = None;
    let job = {
        let h = h.clone();
        let goal = goal.clone();
        tokio::spawn(async move {
            let res = h.run_task(goal.clone(), c, None).await;
            let (ok, summary, trace) = match res {
                Ok(o) => {
                    let trace = h.traces.get_run(&o.run_id).map(|r| r.to_markdown()).unwrap_or_default();
                    (o.success, o.summary, trace)
                }
                Err(e) => (false, format!("{e:#}"), String::new()),
            };
            *LAST.lock().unwrap() = Some((ok, summary, trace));
        })
    };
    if !wait {
        return Ok(format!("Started: {goal}. Poll task_status for live steps."));
    }
    let _ = job.await;
    Ok(task_result_text())
}

fn task_result_text() -> String {
    match LAST.lock().unwrap().clone() {
        Some((ok, summary, trace)) => {
            let tail: String = trace.chars().rev().take(2500).collect::<Vec<_>>().into_iter().rev().collect();
            format!("{}: {}\n\n--- trace (end) ---\n{}", if ok { "DONE" } else { "FAILED" }, summary, tail)
        }
        None => "No finished task yet.".into(),
    }
}

pub fn task_status() -> String {
    let Some(h) = HARNESS.get() else { return "No task has run in this session.".into() };
    let st = h.status();
    if st.running {
        serde_json::json!({
            "running": true,
            "goal": st.goal,
            "step": st.step,
            "thinking": st.thinking_text,
            "action": st.tool_text,
            "latest": st.output_text,
        })
        .to_string()
    } else {
        format!("{{\"running\":false}}\n{}", task_result_text())
    }
}

pub fn task_stop() -> String {
    if let Some(h) = HARNESS.get() {
        h.hub.request_cancel();
    }
    let (k, b) = buadive_cursor::emergency_release_all_inputs();
    format!("Stop requested; released {k} key(s) and {b} mouse button(s).")
}
