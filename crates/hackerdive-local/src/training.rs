//! Training data for "Train my model". Every Teach recording and every chain that worked adds
//! one example: a goal and the steps that did it. The trainer (a Python helper shipped in the
//! `train` folder) fine-tunes a small open model on these examples with LoRA and exports a GGUF
//! file that Hacker Dive runs like any other model. This adapts an existing model to your tasks;
//! it does not build a model from nothing.

use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const SYSTEM: &str = "You plan work for Hacker Dive, an agent that controls a Windows PC. Split the goal into short steps that run one after another. Reply with JSON only: {\"steps\":[...]}";

pub const DEFAULT_BASE: &str = "Qwen/Qwen2.5-1.5B-Instruct";

pub fn root() -> PathBuf {
    if let Some(custom) = std::env::var_os("HACKERDIVE_TRAIN_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(custom);
    }
    buadive_core::paths::local_data_root()
        .unwrap_or_else(std::env::temp_dir)
        .join(crate::DATA_FOLDER)
        .join("training")
}

pub fn dataset_path() -> PathBuf {
    root().join("dataset.jsonl")
}

pub fn example(goal: &str, steps: &[String], source: &str) -> Value {
    json!({
        "messages": [
            {"role": "system", "content": SYSTEM},
            {"role": "user", "content": format!("Goal: {}", goal.trim())},
            {"role": "assistant", "content": json!({"steps": steps}).to_string()}
        ],
        "source": source,
        "added": chrono::Local::now().format("%Y-%m-%d").to_string()
    })
}

pub fn add_example(goal: &str, steps: &[String], source: &str) -> Result<()> {
    add_example_in(&dataset_path(), goal, steps, source)
}

pub fn add_example_in(path: &Path, goal: &str, steps: &[String], source: &str) -> Result<()> {
    anyhow::ensure!(!goal.trim().is_empty() && !steps.is_empty(), "Nothing to learn from");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let line = example(goal, steps, source).to_string();
    // Skip exact repeats so one task run many times doesn't drown out the rest.
    if std::fs::read_to_string(path).map(|t| t.lines().any(|l| same_example(l, goal, steps))).unwrap_or(false) {
        return Ok(());
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).with_context(|| format!("Couldn't open {}", path.display()))?;
    writeln!(f, "{line}")?;
    Ok(())
}

fn same_example(line: &str, goal: &str, steps: &[String]) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return false };
    let user = v.pointer("/messages/1/content").and_then(Value::as_str).unwrap_or("");
    let asst = v.pointer("/messages/2/content").and_then(Value::as_str).unwrap_or("");
    user == format!("Goal: {}", goal.trim()) && asst == json!({"steps": steps}).to_string()
}

pub fn count() -> usize {
    count_in(&dataset_path())
}

pub fn count_in(path: &Path) -> usize {
    std::fs::read_to_string(path).map(|t| t.lines().filter(|l| !l.trim().is_empty()).count()).unwrap_or(0)
}

/// Add another person's shared examples to this PC's set (repeats are skipped).
pub fn merge_from(other: &Path) -> Result<usize> {
    let text = std::fs::read_to_string(other).with_context(|| format!("Couldn't read {}", other.display()))?;
    let mut added = 0;
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let goal = v.pointer("/messages/1/content").and_then(Value::as_str).unwrap_or("").trim_start_matches("Goal: ").to_string();
        let steps: Vec<String> = v
            .pointer("/messages/2/content")
            .and_then(Value::as_str)
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .and_then(|s| s.get("steps").and_then(Value::as_array).cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect();
        let before = count();
        if add_example(&goal, &steps, "shared").is_ok() && count() > before {
            added += 1;
        }
    }
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_and_skips_repeats() {
        let p = std::env::temp_dir().join(format!("hd-train-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let steps = vec!["Open Paint".to_string(), "Click the Pencil button".to_string()];
        add_example_in(&p, "draw in paint", &steps, "teach").unwrap();
        add_example_in(&p, "draw in paint", &steps, "teach").unwrap();
        add_example_in(&p, "open notepad", &["Open Notepad".to_string()], "run").unwrap();
        assert_eq!(count_in(&p), 2);
        let first: Value = serde_json::from_str(std::fs::read_to_string(&p).unwrap().lines().next().unwrap()).unwrap();
        assert_eq!(first["messages"][2]["content"], "{\"steps\":[\"Open Paint\",\"Click the Pencil button\"]}");
        let _ = std::fs::remove_file(&p);
    }
}
