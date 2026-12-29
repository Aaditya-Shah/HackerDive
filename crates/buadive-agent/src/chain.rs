//! Chained goals: a big request such as "set up my YouTube channel fully" is split into a short
//! list of steps, and each step runs as its own task, one after another, shown live.

use buadive_core::{AppConfig, ProviderKind, ReasoningEffort};
use buadive_providers::{ProviderEngine, TurnRequest};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const MAX_STEPS: usize = 8;

/// True while a chain runs, so a step is never split again.
pub static IN_CHAIN: AtomicBool = AtomicBool::new(false);

pub fn in_chain() -> bool {
    IN_CHAIN.load(Ordering::Relaxed)
}

/// A goal is "big" when it names a whole job, or several jobs joined together.
pub fn is_big_goal(text: &str) -> bool {
    let low = format!(" {} ", text.to_lowercase());
    let words = low.split_whitespace().count();
    if words < 5 {
        return false;
    }
    const WHOLE: &[&str] = &[
        " fully", " completely", " end to end", " end-to-end", " from scratch", " everything",
        " set up my", " setup my", " set up a ", " build me ", " make me a complete", " all of it",
    ];
    let joins = low.matches(" and then ").count() + low.matches(", then ").count() + low.matches(" then ").count()
        + low.matches("; ").count() + low.matches(" after that ").count();
    let ands = low.matches(" and ").count();
    WHOLE.iter().any(|k| low.contains(k)) || joins >= 1 && words >= 8 || ands >= 3
}

const PLAN_PROMPT: &str = "You plan work for Hacker Dive, an agent that controls a Windows PC (apps, browser, keyboard, mouse).\n\
Split the user's goal into 3 to 8 steps that run one after another. Each step:\n\
- is one short sentence that starts with a verb and names the app or website to use;\n\
- can be finished on its own on the screen;\n\
- uses the site the user named when they named one.\n\
If a step needs an account, write it as \"Open <site> and ask the user to sign in if needed\".\n\
If a step would post publicly, publish, upload, send, buy or pay, write it as \"Prepare ... and ask the user to confirm before publishing\".\n\
Reply with JSON only: {\"steps\":[\"...\",\"...\"]}";

/// Pull the step list out of a model's answer: JSON object, JSON array, or numbered lines.
pub fn parse_steps(raw: &str) -> Vec<String> {
    let clean = |v: &[Value]| -> Vec<String> {
        v.iter()
            .filter_map(|s| s.as_str().or_else(|| s.get("step").and_then(Value::as_str)))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .take(MAX_STEPS)
            .collect()
    };
    if let (Some(a), Some(b)) = (raw.find('{'), raw.rfind('}')) {
        if let Ok(v) = serde_json::from_str::<Value>(&raw[a..=b]) {
            if let Some(arr) = v.get("steps").and_then(Value::as_array) {
                return clean(arr);
            }
        }
    }
    if let (Some(a), Some(b)) = (raw.find('['), raw.rfind(']')) {
        if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&raw[a..=b]) {
            return clean(&arr);
        }
    }
    raw.lines()
        .map(|l| l.trim().trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | ')' | '-' | '*' | ' ')))
        .map(str::trim)
        .filter(|l| l.split_whitespace().count() >= 3)
        .map(str::to_string)
        .take(MAX_STEPS)
        .collect()
}

/// Ask for a step list. Helpers (cloud providers) plan first when set, since they plan best;
/// otherwise the chosen provider, or the built-in engine.
pub async fn plan(base: &ProviderEngine, cfg: &AppConfig, helpers: &[ProviderKind], goal: &str) -> Vec<String> {
    let user = format!("Goal: {goal}{}", hackerdive_local::skills::for_goal(goal));
    let limit = Duration::from_secs(match cfg.local.fallback_timeout_secs { 0 => 60, n => n as u64 });
    let mut order: Vec<ProviderKind> = helpers.to_vec();
    if !cfg.provider.is_local() {
        order.insert(0, cfg.provider.clone());
    }
    for kind in order {
        let fallback = buadive_providers::discovery::fallback_models(&kind).first().map(|m| m.id.clone()).unwrap_or_default();
        let model = if kind == cfg.provider { cfg.model.clone() } else { cfg.model_for(&kind, &fallback) };
        let req = TurnRequest {
            system_prompt: PLAN_PROMPT.to_string(),
            prompt: user.clone(),
            images: Vec::new(),
            model,
            effort: ReasoningEffort::Low,
            new_session: true,
        };
        let engine = base.for_account(cfg.account_id(&kind));
        if let Ok(Ok(r)) = tokio::time::timeout(limit, engine.send_turn(&kind, cfg.api_for(&kind), &req, None)).await {
            let steps = parse_steps(&r.raw_text);
            if steps.len() >= 2 {
                return steps;
            }
        }
    }
    if cfg.provider.is_local() {
        return plan_local(cfg, &user).await;
    }
    Vec::new()
}

async fn plan_local(cfg: &AppConfig, user: &str) -> Vec<String> {
    if hackerdive_local::hub().installed().is_empty() || cfg.local.no_model {
        return Vec::new();
    }
    let Ok(ep) = hackerdive_local::hub().endpoint(&cfg.model, &hackerdive_local::current_engine_settings()).await else {
        return Vec::new();
    };
    let body = json!({
        "messages": [{"role": "system", "content": PLAN_PROMPT}, {"role": "user", "content": user}],
        "temperature": 0.2,
        "max_tokens": 600,
        "chat_template_kwargs": {"enable_thinking": false},
        "response_format": {"type": "json_schema", "json_schema": {"name": "hacker_dive_chain", "strict": true, "schema": {
            "type": "object",
            "properties": {"steps": {"type": "array", "minItems": 2, "maxItems": MAX_STEPS, "items": {"type": "string"}}},
            "required": ["steps"]
        }}}
    });
    let http = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(300)).build().unwrap_or_default();
    let Ok(resp) = http.post(format!("{}/chat/completions", ep.base_url)).bearer_auth(&ep.api_key).json(&body).send().await else {
        return Vec::new();
    };
    let Ok(v) = resp.json::<Value>().await else { return Vec::new() };
    parse_steps(v.pointer("/choices/0/message/content").and_then(Value::as_str).unwrap_or(""))
}

const LEARN_PROMPT: &str = "You write skill notes for Hacker Dive, an agent that controls a Windows PC with mouse and keyboard.\n\
Write a practical skill note for the tool the user names. Use its official documentation (search the web if you can).\n\
Include: how to open it on Windows; the main menu paths; essential keyboard shortcuts; numbered steps for the 3 to 5 most common tasks; \
and, if it has a scripting console (for example Blender's Python console, AutoCAD's command line, FreeCAD macros), a short ready-to-paste script and exactly where to paste it.\n\
Never include passwords, keys or personal data. Plain Markdown, under 400 words.\n\
First line exactly: keywords: <4 to 8 comma-separated words people use to ask for this tool>";

/// Ask a cloud provider (helpers first) to write a skill for a tool, then save it on this PC.
pub async fn learn_skill(base: &ProviderEngine, cfg: &AppConfig, topic: &str) -> anyhow::Result<std::path::PathBuf> {
    let topic = topic.trim();
    anyhow::ensure!(!topic.is_empty(), "Type the app or website to learn, for example Blender");
    let mut order: Vec<ProviderKind> = cfg.local.fallback.iter().filter(|p| !p.is_local()).cloned().collect();
    if !cfg.provider.is_local() && !order.contains(&cfg.provider) {
        order.insert(0, cfg.provider.clone());
    }
    anyhow::ensure!(!order.is_empty(), "Learning a skill needs a cloud helper. Pick one under Helpers on the Models page, or add the skill yourself.");
    let limit = Duration::from_secs(match cfg.local.fallback_timeout_secs { 0 => 120, n => (n as u64).max(90) });
    let mut last = anyhow::anyhow!("No helper answered");
    for kind in order {
        let fallback = buadive_providers::discovery::fallback_models(&kind).first().map(|m| m.id.clone()).unwrap_or_default();
        let model = if kind == cfg.provider { cfg.model.clone() } else { cfg.model_for(&kind, &fallback) };
        let req = TurnRequest {
            system_prompt: LEARN_PROMPT.to_string(),
            prompt: format!("Tool: {topic}"),
            images: Vec::new(),
            model,
            effort: ReasoningEffort::Medium,
            new_session: true,
        };
        let engine = base.for_account(cfg.account_id(&kind));
        match tokio::time::timeout(limit, engine.send_turn(&kind, cfg.api_for(&kind), &req, None)).await {
            Ok(Ok(r)) => {
                let (keywords, body) = split_learned(topic, &r.raw_text);
                if body.split_whitespace().count() < 30 {
                    last = anyhow::anyhow!("{} gave too short an answer", kind.short_name());
                    continue;
                }
                let source = format!("learned with {} on {}", kind.short_name(), chrono::Local::now().format("%Y-%m-%d"));
                return hackerdive_local::skills::save(&title_case(topic), &keywords, &source, &body);
            }
            Ok(Err(e)) => last = e,
            Err(_) => last = anyhow::anyhow!("{} took too long", kind.short_name()),
        }
    }
    Err(last)
}

fn title_case(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Separate the "keywords:" line from the note; the tool's own name is always a keyword.
pub fn split_learned(topic: &str, raw: &str) -> (Vec<String>, String) {
    let mut keywords = vec![topic.trim().to_lowercase()];
    let mut body = Vec::new();
    for line in raw.trim().trim_start_matches("```markdown").trim_start_matches("```").lines() {
        let l = line.trim().trim_start_matches(['*', '#', ' ']);
        if keywords.len() == 1 && l.to_ascii_lowercase().starts_with("keywords:") {
            for k in l[9..].split(',') {
                let k = k.trim().trim_matches(['*', '`', '.']).to_lowercase();
                if k.len() >= 3 && !keywords.contains(&k) {
                    keywords.push(k);
                }
            }
            continue;
        }
        body.push(line);
    }
    let body = body.join("\n").trim().trim_end_matches("```").trim().to_string();
    (keywords.into_iter().take(9).collect(), body)
}

/// What one step's task is told: the step, plus the whole goal for context.
pub fn step_goal(goal: &str, steps: &[String], i: usize) -> String {
    format!("Step {} of {}: {}\n(Part of the bigger goal: \"{}\". Do only this step, then say done.)", i + 1, steps.len(), steps[i], goal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spots_big_goals() {
        assert!(is_big_goal("set up my youtube channel fully"));
        assert!(is_big_goal("research my niche, then make a logo in Google Flow and then write the channel description"));
        assert!(!is_big_goal("open paint"));
        assert!(!is_big_goal("draw a cat in paint"));
        assert!(!is_big_goal("search for rust tutorials on youtube"));
    }

    #[test]
    fn splits_learned_notes() {
        let (k, b) = split_learned("Blender", "keywords: blender, 3d, Render, uv\n# Blender\nPress F3 to search.");
        assert_eq!(k, vec!["blender", "render"]);
        assert!(b.starts_with("# Blender"));
    }

    #[test]
    fn parses_step_lists() {
        assert_eq!(parse_steps(r#"Sure: {"steps":["Open YouTube Studio","Write a description"]}"#).len(), 2);
        assert_eq!(parse_steps(r#"["Open Flow and make a logo","Upload it"]"#).len(), 2);
        let s = parse_steps("1. Open YouTube Studio in Chrome\n2) Make a logo in Google Flow\n- Write the channel title");
        assert_eq!(s, vec!["Open YouTube Studio in Chrome", "Make a logo in Google Flow", "Write the channel title"]);
    }
}
