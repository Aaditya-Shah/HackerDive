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

/// A step that only needs writing or thinking, not the screen, so it can run at the same
/// time as other steps: "Research popular gaming channel names", "Write the channel description".
pub fn is_text_step(step: &str) -> bool {
    let low = step.trim().to_lowercase();
    const VERBS: &[&str] = &[
        "research", "write", "draft", "brainstorm", "generate", "summarize", "summarise", "suggest", "outline",
        "think of", "come up with", "list", "plan", "compose", "decide", "choose a name", "pick a name", "find ideas",
    ];
    const SCREEN: &[&str] = &[
        "open ", "click", "type ", "paste", "upload", " in chrome", " in edge", "browser", " studio", " app",
        "sign in", "log in", "save ", "publish", "download", "install", "go to ", "on the screen", "in blender",
        "in paint", "in autocad", "in google flow", "website", ".com",
    ];
    VERBS.iter().any(|v| low.starts_with(v)) && !SCREEN.iter().any(|w| low.contains(w))
}

const TEXT_PROMPT: &str = "You help Hacker Dive, a desktop agent, with one step of a bigger goal. Do the step yourself in writing \
(research from what you know or can search, then write the result). Reply with the result only: no preamble, under 250 words.";

/// Run a writing or research step with a model, no screen. Helpers first, then the chosen
/// cloud provider, then the built-in engine.
pub async fn text_step(base: ProviderEngine, cfg: AppConfig, goal: String, step: String) -> Option<String> {
    let user = format!("Bigger goal: {goal}\nThis step: {step}");
    let limit = Duration::from_secs(match cfg.local.fallback_timeout_secs { 0 => 60, n => n as u64 });
    let mut order: Vec<ProviderKind> = cfg.local.fallback.iter().filter(|p| !p.is_local()).cloned().collect();
    if !cfg.provider.is_local() && !order.contains(&cfg.provider) {
        order.insert(0, cfg.provider.clone());
    }
    for kind in order {
        let fallback = buadive_providers::discovery::fallback_models(&kind).first().map(|m| m.id.clone()).unwrap_or_default();
        let model = if kind == cfg.provider { cfg.model.clone() } else { cfg.model_for(&kind, &fallback) };
        let req = TurnRequest {
            system_prompt: TEXT_PROMPT.to_string(),
            prompt: user.clone(),
            images: Vec::new(),
            model,
            effort: ReasoningEffort::Low,
            new_session: true,
        };
        let engine = base.for_account(cfg.account_id(&kind));
        if let Ok(Ok(r)) = tokio::time::timeout(limit, engine.send_turn(&kind, cfg.api_for(&kind), &req, None)).await {
            let t = r.raw_text.trim().to_string();
            if !t.is_empty() {
                return Some(t);
            }
        }
    }
    if !cfg.provider.is_local() || cfg.local.no_model || hackerdive_local::hub().installed().is_empty() {
        return None;
    }
    let ep = hackerdive_local::hub().endpoint(&cfg.model, &hackerdive_local::current_engine_settings()).await.ok()?;
    let body = json!({
        "messages": [{"role": "system", "content": TEXT_PROMPT}, {"role": "user", "content": user}],
        "temperature": 0.4,
        "max_tokens": 500,
        "chat_template_kwargs": {"enable_thinking": false}
    });
    let http = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(300)).build().unwrap_or_default();
    let v: Value = http.post(format!("{}/chat/completions", ep.base_url)).bearer_auth(&ep.api_key).json(&body).send().await.ok()?.json().await.ok()?;
    v.pointer("/choices/0/message/content").and_then(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Keep a chain that worked as a skill, so the same kind of goal reuses its steps next time.
pub fn remember_run(goal: &str, steps: &[String]) {
    const STOP: &[&str] = &[
        "make", "with", "that", "this", "then", "from", "into", "have", "please", "fully", "setup", "your", "mine",
        "about", "also", "just", "some", "them", "there", "what", "when", "will", "want", "need", "could", "would",
    ];
    let words: Vec<String> = goal
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 4 && !STOP.contains(w))
        .map(str::to_string)
        .collect();
    if words.is_empty() {
        return;
    }
    // Two-word phrases match far less by accident than single words.
    let mut keywords: Vec<String> = words.windows(2).map(|w| format!("{} {}", w[0], w[1])).take(4).collect();
    if keywords.is_empty() {
        keywords.push(words[0].clone());
    }
    let name: String = goal.split_whitespace().take(7).collect::<Vec<_>>().join(" ");
    let mut body = format!("These steps worked before for: \"{goal}\"\n");
    for (i, s) in steps.iter().enumerate() {
        body.push_str(&format!("{}. {s}\n", i + 1));
    }
    let source = format!("saved from a run that worked on {}", chrono::Local::now().format("%Y-%m-%d"));
    let _ = hackerdive_local::skills::save(&name, &keywords, &source, &body);
    let _ = hackerdive_local::training::add_example(goal, steps, "run");
}

/// What one step's task is told: the step, plus the whole goal for context.
pub fn step_goal(goal: &str, steps: &[String], i: usize, notes: &str) -> String {
    let mut g = format!("Step {} of {}: {}\n(Part of the bigger goal: \"{}\". Do only this step, then say done.)", i + 1, steps.len(), steps[i], goal);
    if !notes.is_empty() {
        let n: String = notes.chars().take(1500).collect();
        g.push_str(&format!("\nResults from earlier steps you can use (type them where needed):\n{n}"));
    }
    g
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
    fn sorts_text_steps() {
        assert!(is_text_step("Research popular names for a gaming channel"));
        assert!(is_text_step("Write a channel description under 1000 characters"));
        assert!(!is_text_step("Open YouTube Studio and paste the description"));
        assert!(!is_text_step("Write the title in YouTube Studio"));
        assert!(!is_text_step("Make a logo in Google Flow"));
    }

    #[test]
    fn parses_step_lists() {
        assert_eq!(parse_steps(r#"Sure: {"steps":["Open YouTube Studio","Write a description"]}"#).len(), 2);
        assert_eq!(parse_steps(r#"["Open Flow and make a logo","Upload it"]"#).len(), 2);
        let s = parse_steps("1. Open YouTube Studio in Chrome\n2) Make a logo in Google Flow\n- Write the channel title");
        assert_eq!(s, vec!["Open YouTube Studio in Chrome", "Make a logo in Google Flow", "Write the channel title"]);
    }
}
