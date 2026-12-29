//! `hackerdive models …`: manage and test built-in models from a terminal or script.

use anyhow::{anyhow, Result};
use clap::Subcommand;
use hackerdive_local::library::DownloadPlan;
use hackerdive_local::{fmt_bytes, hf, hub};
use std::time::Duration;

#[derive(Subcommand)]
pub enum ModelsCmd {
    /// Show downloaded models and this computer's memory
    List,
    /// Search Hugging Face for GGUF models
    Search { query: String },
    /// List a repo's builds with size and whether each fits here
    Files { repo: String },
    /// Download a model: `owner/repo` (picks the build that fits) or `owner/repo:Q4_K_M`
    Pull { reference: String },
    /// Delete a downloaded model by its key (see `list`)
    Rm { key: String },
    /// Make a downloaded model the built-in model (key from `list`, or auto)
    Use { key: String },
    /// Show the suggested models, screen agents first
    Picks,
    /// Load a model and ask it one question, to check that the engine works
    Ask {
        prompt: String,
        #[arg(long, default_value = "auto")]
        model: String,
    },
}

pub fn run(cmd: ModelsCmd) -> Result<()> {
    let cfg = buadive_core::AppConfig::load();
    hackerdive_local::apply_config(&cfg.local);
    let token = cfg.local.hf_token.clone();
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async move {
        let hw = hub().hardware();
        match cmd {
            ModelsCmd::List => {
                println!("This PC: {}", hw.summary());
                println!("Models folder: {}", hub().library.root().display());
                let list = hub().installed();
                if list.is_empty() {
                    println!("No models yet. Try: hackerdive models pull {}", hackerdive_local::catalog::starter_for(&hw).repo);
                }
                for m in list {
                    println!("{:<60} {:>9}  {}", m.key, fmt_bytes(m.size), if m.vision() { "vision" } else { "text" });
                }
            }
            ModelsCmd::Search { query } => {
                for h in hf::search(&hub().http(), &query, true, &token).await? {
                    println!("{:<60} {:>10} downloads{}", h.id, h.downloads, if h.looks_vision() { "  vision" } else { "" });
                }
            }
            ModelsCmd::Files { repo } => {
                let (repo, _) = hf::parse_repo_ref(&repo).ok_or_else(|| anyhow!("Use owner/repo"))?;
                let files = hf::repo_files(&hub().http(), &repo, &token).await?;
                let mm = files.best_mmproj().map(|m| m.size).unwrap_or(0);
                let rec = hf::recommend(&files, &hw).map(|v| v.quant.clone());
                for v in &files.variants {
                    let e = hackerdive_local::fit::estimate(&hw, v.size, mm, files.params_b);
                    println!(
                        "{:<12} {:>9}  {}{}",
                        v.quant,
                        fmt_bytes(v.size),
                        e.label,
                        if rec.as_deref() == Some(v.quant.as_str()) { "  <- recommended" } else { "" }
                    );
                }
                if files.variants.is_empty() {
                    println!("No GGUF files in {repo}. Search for a GGUF version of it.");
                }
            }
            ModelsCmd::Pull { reference } => {
                let (repo, quant) = hf::parse_repo_ref(&reference).ok_or_else(|| anyhow!("Use owner/repo or owner/repo:QUANT"))?;
                let files = hf::repo_files(&hub().http(), &repo, &token).await?;
                let variant = match &quant {
                    Some(q) => files.variants.iter().find(|v| v.quant.eq_ignore_ascii_case(q)).cloned(),
                    None => hf::recommend(&files, &hw).cloned(),
                }
                .ok_or_else(|| anyhow!("No matching GGUF build in {repo}"))?;
                let plan = DownloadPlan {
                    repo: repo.clone(),
                    variant,
                    mmproj: files.best_mmproj().cloned(),
                    params_b: files.params_b,
                    token: token.clone(),
                };
                let key = hub().start_download(&tokio::runtime::Handle::current(), plan);
                loop {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    let Some(j) = hub().job(&key) else { break };
                    eprint!("\r{:>5.1}%  {} of {}   ", j.fraction() * 100.0, fmt_bytes(j.done_bytes), fmt_bytes(j.total_bytes));
                    match j.state {
                        hackerdive_local::library::JobState::Done => {
                            eprintln!();
                            println!("Ready: {key}");
                            break;
                        }
                        hackerdive_local::library::JobState::Failed(m) => return Err(anyhow!(m)),
                        hackerdive_local::library::JobState::Cancelled => return Err(anyhow!("cancelled")),
                        _ => {}
                    }
                }
            }
            ModelsCmd::Rm { key } => {
                let freed = hub().delete(&key).await?;
                println!("Deleted {key} ({} freed)", fmt_bytes(freed));
            }
            ModelsCmd::Use { key } => println!("{}", crate::hd_api::models_use(&key)?),
            ModelsCmd::Picks => print!("{}", crate::hd_api::models_picks()),
            ModelsCmd::Ask { prompt, model } => {
                let ep = hub().endpoint(&model, &hackerdive_local::current_engine_settings()).await?;
                let resp: serde_json::Value = reqwest::Client::new()
                    .post(format!("{}/chat/completions", ep.base_url))
                    .bearer_auth(&ep.api_key)
                    .json(&serde_json::json!({
                        "messages": [{"role": "user", "content": prompt}],
                        "max_tokens": 256,
                        "chat_template_kwargs": {"enable_thinking": false}
                    }))
                    .send()
                    .await?
                    .json()
                    .await?;
                println!("{}", resp.pointer("/choices/0/message/content").and_then(|v| v.as_str()).unwrap_or("(no answer)"));
                hub().engine.stop().await;
            }
        }
        Ok(())
    })
}
