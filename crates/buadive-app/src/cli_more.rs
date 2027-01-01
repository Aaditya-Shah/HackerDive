//! `hackerdive skills|train|settings …`: the same operations the MCP server offers, for people
//! and for AI agents that prefer a shell.

use crate::hd_api as api;
use anyhow::Result;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum SkillsCmd {
    /// List saved skills and the words that trigger them
    List,
    /// Print a skill's file
    Show { name: String },
    /// Learn an app or site from its docs with a cloud helper (e.g. Blender)
    Learn { topic: String },
    /// Save a skill: --keywords "blender,3d" and the steps as text or @file.md
    Add {
        name: String,
        #[arg(long, default_value = "")]
        keywords: String,
        body: String,
    },
    /// Delete a skill
    Rm { name: String },
}

#[derive(Subcommand)]
pub enum TrainCmd {
    /// Show how many examples there are and where the files live
    Status,
    /// Add an example: a goal and its steps, e.g. add "save in paint" "Press Ctrl+S"
    Add { goal: String, steps: Vec<String> },
    /// Print the exact training command for this PC
    Command {
        #[arg(long, default_value = "MyDive")]
        name: String,
    },
    /// Train on this PC with Python and add the new model
    Run {
        #[arg(long, default_value = "MyDive")]
        name: String,
    },
}

#[derive(Subcommand)]
pub enum SettingsCmd {
    /// Show the settings an agent can read and change
    Show,
    /// Change one: thinking on|off, live_watch on|off, talk_back on|off, helpers gemini,codex, helper_timeout_secs 60, provider local, model <key>
    Set { key: String, value: String },
}

fn rt() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread().enable_all().build()?)
}

pub fn skills(cmd: SkillsCmd) -> Result<()> {
    let out = match cmd {
        SkillsCmd::List => api::skills_list(),
        SkillsCmd::Show { name } => api::skill_show(&name)?,
        SkillsCmd::Learn { topic } => rt()?.block_on(api::skill_learn(&topic))?,
        SkillsCmd::Add { name, keywords, body } => {
            let body = match body.strip_prefix('@') {
                Some(path) => std::fs::read_to_string(path)?,
                None => body,
            };
            let kw: Vec<String> = keywords.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            api::skill_add(&name, &kw, &body)?
        }
        SkillsCmd::Rm { name } => rt()?.block_on(api::skill_rm(&name, false))?,
    };
    println!("{}", out.trim_end());
    Ok(())
}

pub fn train(cmd: TrainCmd) -> Result<()> {
    let out = match cmd {
        TrainCmd::Status => api::train_status(),
        TrainCmd::Add { goal, steps } => api::train_add(&goal, &steps)?,
        TrainCmd::Command { name } => api::train_command(&name),
        TrainCmd::Run { name } => api::train_run(&name)?,
    };
    println!("{}", out.trim_end());
    Ok(())
}

pub fn settings(cmd: SettingsCmd) -> Result<()> {
    let out = match cmd {
        SettingsCmd::Show => api::settings_show(),
        SettingsCmd::Set { key, value } => api::settings_set(&key, &value)?,
    };
    println!("{}", out.trim_end());
    Ok(())
}
