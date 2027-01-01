//! Runs small screen-agent models (UI-TARS, ShowUI, MAI-UI) in their own native format:
//! screenshot in, one action out ("click(start_box='(512,300)')"), Hacker Dive does the action,
//! repeat. These models are trained on that loop, not on Hacker Dive's JSON plans.

use crate::executor::ToolExecutor;
use crate::harness::LiveStatus;
use buadive_core::{AppConfig, SteeringHub};
use parking_lot::RwLock;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const MAX_STEPS: usize = 15;

pub fn is_screen_agent(model_key: &str) -> bool {
    family(model_key).is_some()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Family {
    UiTars,
    ShowUi,
    MaiUi,
}

fn family(model_key: &str) -> Option<Family> {
    let m = model_key.to_ascii_lowercase().replace('_', "-");
    if m.contains("ui-tars") || m.contains("uitars") {
        Some(Family::UiTars)
    } else if m.contains("showui") {
        Some(Family::ShowUi)
    } else if m.contains("mai-ui") || m.contains("maiui") {
        Some(Family::MaiUi)
    } else {
        None
    }
}

const TARS_PROMPT: &str = r#"You are a GUI agent. You are given a task and your action history, with screenshots. You need to perform the next action to complete the task.

## Output Format
```
Thought: ...
Action: ...
```

## Action Space
click(start_box='<|box_start|>(x1,y1)<|box_end|>')
left_double(start_box='<|box_start|>(x1,y1)<|box_end|>')
right_single(start_box='<|box_start|>(x1,y1)<|box_end|>')
drag(start_box='<|box_start|>(x1,y1)<|box_end|>', end_box='<|box_start|>(x3,y3)<|box_end|>')
hotkey(key='')
type(content='') #If you want to submit your input, use "\n" at the end of `content`.
scroll(start_box='<|box_start|>(x1,y1)<|box_end|>', direction='down or up or right or left')
wait() #Sleep for 5s and take a screenshot to check for any changes.
finished(content='')
call_user() # Submit the task and call the user when the task is unsolvable, or when you need the user's help.

## Note
- Use English in `Thought` part.
- Summarize your next action (with its target element) in one sentence in `Thought` part.
- Coordinates are relative, from 0 to 1000 across the screenshot.
"#;

const SHOWUI_PROMPT: &str = "You are an assistant trained to navigate the Windows desktop. Given a task instruction, a screen observation, and an action history sequence, output the next action and wait for the next observation. Here is the action space:\n1. CLICK: Click on an element, value is not applicable and the position [x,y] is required.\n2. INPUT: Type a string into an element, value is the string to type and the position [x,y] is required.\n3. HOVER: Hover on an element, value is not applicable and the position [x,y] is required.\n4. ENTER: Enter operation, value and position are not applicable.\n5. SCROLL: Scroll the screen, value is the direction to scroll and the position is not applicable.\n6. ANSWER: Answer the question or finish, value is the answer and the position is not applicable.\nFormat the action as a dictionary with the following keys: {'action': 'ACTION_TYPE', 'value': 'element', 'position': [x,y]}. Position represents the relative coordinates on the screenshot and should be scaled to a range of 0-1.";

/// One action the model asked for, in screen-independent terms.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Click { x: f32, y: f32, double: bool, right: bool },
    Type { text: String, enter: bool, at: Option<(f32, f32)> },
    Hotkey(String),
    Scroll(String),
    Drag { from: (f32, f32), to: (f32, f32) },
    Wait,
    Done(String),
}

/// Model coordinates are either 0..1 fractions or 0..1000 per-mille; returns 0..1 fractions.
fn norm(x: f32, y: f32) -> (f32, f32) {
    if x <= 1.0 && y <= 1.0 {
        (x, y)
    } else {
        ((x / 1000.0).clamp(0.0, 1.0), (y / 1000.0).clamp(0.0, 1.0))
    }
}

fn numbers(s: &str) -> Vec<f32> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        if c.is_ascii_digit() || c == '.' {
            cur.push(c);
        } else if !cur.is_empty() {
            if let Ok(v) = cur.parse() {
                out.push(v);
            }
            cur.clear();
        }
    }
    if let Ok(v) = cur.parse() {
        out.push(v);
    }
    out
}

/// First point in a box string: "(x,y)" or "[x1,y1,x2,y2]" (centre of the box).
fn point(s: &str) -> Option<(f32, f32)> {
    let n = numbers(s);
    match n.len() {
        2 | 3 => Some(norm(n[0], n[1])),
        4.. => Some(norm((n[0] + n[2]) / 2.0, (n[1] + n[3]) / 2.0)),
        _ => None,
    }
}

fn quoted(s: &str, key: &str) -> Option<String> {
    let i = s.find(&format!("{key}="))? + key.len() + 1;
    let rest = &s[i..];
    let q = rest.chars().next()?;
    if q != '\'' && q != '"' {
        return None;
    }
    let body = &rest[1..];
    let end = body.find(q)?;
    Some(body[..end].replace("\\n", "\n").replace("\\'", "'"))
}

fn dict_value<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    let pat_a = format!("'{key}':");
    let pat_b = format!("\"{key}\":");
    let i = s.find(&pat_a).map(|i| i + pat_a.len()).or_else(|| s.find(&pat_b).map(|i| i + pat_b.len()))?;
    Some(s[i..].trim_start())
}

fn dict_str(s: &str, key: &str) -> Option<String> {
    let v = dict_value(s, key)?;
    let q = v.chars().next()?;
    if q != '\'' && q != '"' {
        return None;
    }
    let end = v[1..].find(q)?;
    Some(v[1..1 + end].to_string())
}

/// Reads an action from any of the three output styles.
pub fn parse(raw: &str) -> Option<Act> {
    let text = raw.trim();
    // UI-TARS style: "Action: click(start_box='(x,y)')"
    let action_line = text.rsplit_once("Action:").map(|(_, a)| a.trim()).unwrap_or(text);
    let lower = action_line.to_ascii_lowercase();
    let call = |name: &str| lower.starts_with(&format!("{name}("));
    if call("click") || call("left_single") || call("left_double") || call("right_single") || call("double_click") || call("right_click") {
        let (x, y) = point(&quoted(action_line, "start_box").or_else(|| quoted(action_line, "point")).unwrap_or_else(|| action_line.to_string()))?;
        return Some(Act::Click { x, y, double: lower.contains("double"), right: lower.starts_with("right") });
    }
    if call("type") {
        let content = quoted(action_line, "content").unwrap_or_default();
        let enter = content.ends_with('\n');
        return Some(Act::Type { text: content.trim_end_matches('\n').to_string(), enter, at: None });
    }
    if call("hotkey") || call("press") {
        let key = quoted(action_line, "key").or_else(|| quoted(action_line, "keys"))?;
        return Some(Act::Hotkey(key.trim().to_ascii_lowercase().replace(' ', "+")));
    }
    if call("scroll") {
        return Some(Act::Scroll(quoted(action_line, "direction").unwrap_or_else(|| "down".into())));
    }
    if call("drag") {
        let from = point(&quoted(action_line, "start_box")?)?;
        let to = point(&quoted(action_line, "end_box")?)?;
        return Some(Act::Drag { from, to });
    }
    if call("wait") {
        return Some(Act::Wait);
    }
    if call("finished") || call("call_user") {
        return Some(Act::Done(quoted(action_line, "content").unwrap_or_else(|| "Finished.".into())));
    }
    // ShowUI / JSON style: {'action': 'CLICK', 'value': None, 'position': [0.5, 0.4]}
    let action = dict_str(text, "action").or_else(|| dict_str(text, "name"))?.to_ascii_lowercase();
    let pos = dict_value(text, "position").or_else(|| dict_value(text, "coordinate")).and_then(|v| {
        let end = v.find(']').map(|e| e + 1).unwrap_or(v.len());
        point(&v[..end])
    });
    let value = dict_str(text, "value").or_else(|| dict_str(text, "text"));
    match action.as_str() {
        "click" | "tap" | "left_click" => pos.map(|(x, y)| Act::Click { x, y, double: false, right: false }),
        "double_click" => pos.map(|(x, y)| Act::Click { x, y, double: true, right: false }),
        "right_click" => pos.map(|(x, y)| Act::Click { x, y, double: false, right: true }),
        "input" | "type" => Some(Act::Type { text: value.unwrap_or_default(), enter: false, at: pos }),
        "enter" => Some(Act::Hotkey("enter".into())),
        "scroll" | "swipe" => Some(Act::Scroll(value.unwrap_or_else(|| "down".into()).to_ascii_lowercase())),
        "hotkey" | "key" | "press" => value.map(|k| Act::Hotkey(k.to_ascii_lowercase().replace(' ', "+"))),
        "hover" => pos.map(|(x, y)| Act::Click { x, y, double: false, right: false }),
        "answer" | "terminate" | "finished" | "done" | "stop" => Some(Act::Done(value.unwrap_or_else(|| "Finished.".into()))),
        "wait" => Some(Act::Wait),
        _ => None,
    }
}

fn describe(a: &Act) -> String {
    match a {
        Act::Click { x, y, double, right } => format!(
            "{} at ({:.0},{:.0})",
            if *double { "double-click" } else if *right { "right-click" } else { "click" },
            x * 1000.0,
            y * 1000.0
        ),
        Act::Type { text, .. } => format!("type '{text}'"),
        Act::Hotkey(k) => format!("press {k}"),
        Act::Scroll(d) => format!("scroll {d}"),
        Act::Drag { .. } => "drag".into(),
        Act::Wait => "wait".into(),
        Act::Done(s) => format!("finished: {s}"),
    }
}

/// Runs the screen-agent loop. Returns (success, summary).
pub async fn run(
    exec: &ToolExecutor,
    goal: &str,
    cfg: &AppConfig,
    hub: &SteeringHub,
    live: &Arc<RwLock<LiveStatus>>,
) -> (bool, String) {
    let fam = family(&cfg.model).unwrap_or(Family::UiTars);
    let ep = match hackerdive_local::hub().endpoint(&cfg.model, &hackerdive_local::current_engine_settings()).await {
        Ok(ep) => ep,
        Err(e) => return (false, format!("{e:#}")),
    };
    if !ep.vision {
        return (false, "This screen agent model was downloaded without its vision file, so it can't see the screen. Delete it and download it again.".into());
    }
    let http = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(600)).build().unwrap_or_default();
    let mut history: Vec<String> = Vec::new();
    let watch = cfg.local.live_watch.then(|| crate::live::LiveWatch::start(5));
    for step in 0..MAX_STEPS {
        if hub.is_cancelled() {
            return (false, "Cancelled by user.".into());
        }
        let shot = match buadive_cursor::capture_screenshot(buadive_cursor::ScreenResolution::P720, buadive_cursor::ScreenshotScope::Screen, &[]) {
            Ok(s) => s,
            Err(e) => return (false, format!("Couldn't capture the screen: {e:#}")),
        };
        {
            let mut st = live.write();
            st.thinking_text = format!("Screen agent · step {} · looking", step + 1);
        }
        let hist = if history.is_empty() { "None".to_string() } else { history.join("\n") };
        let (system, user) = match fam {
            Family::ShowUi => (SHOWUI_PROMPT.to_string(), format!("Task: {goal}\nAction history: {hist}")),
            _ => (TARS_PROMPT.to_string(), format!("## User Instruction\n{goal}\n\n## Action History\n{hist}")),
        };
        let body = json!({
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": [
                    {"type": "text", "text": user},
                    {"type": "image_url", "image_url": {"url": format!("data:{};base64,{}", shot.mime_type, shot.base64_data)}}
                ]}
            ],
            "temperature": 0.0,
            "max_tokens": 300,
            "cache_prompt": true,
            "chat_template_kwargs": {"enable_thinking": false}
        });
        let resp: Value = match http
            .post(format!("{}/chat/completions", ep.base_url))
            .bearer_auth(&ep.api_key)
            .json(&body)
            .send()
            .await
        {
            Ok(r) => match r.json().await {
                Ok(v) => v,
                Err(e) => return (false, format!("The engine sent an unreadable answer: {e}")),
            },
            Err(e) => return (false, format!("The built-in engine didn't answer: {e}")),
        };
        let text = resp.pointer("/choices/0/message/content").and_then(Value::as_str).unwrap_or("").to_string();
        let Some(act) = parse(&text) else {
            return (false, format!("The screen agent gave an answer Hacker Dive couldn't use: {}", text.chars().take(160).collect::<String>()));
        };
        history.push(format!("Step {}: {}", step + 1, describe(&act)));
        let px = |(fx, fy): (f32, f32)| {
            (
                shot.orig_left + (fx * shot.orig_width as f32).round() as i32,
                shot.orig_top + (fy * shot.orig_height as f32).round() as i32,
            )
        };
        let (tool, args) = match &act {
            Act::Done(s) => return (true, s.clone()),
            Act::Wait => {
                match watch.as_ref() {
                    // Wait until the screen stops changing rather than a fixed pause.
                    Some(w) => {
                        w.wait_still(Duration::from_millis(500), Duration::from_secs(6)).await;
                    }
                    None => tokio::time::sleep(Duration::from_secs(2)).await,
                }
                continue;
            }
            Act::Click { x, y, double, right } => {
                let (sx, sy) = px((*x, *y));
                ("click", json!({"x": sx, "y": sy, "double": double, "right": right}))
            }
            Act::Type { text, enter, at } => {
                if let Some(p) = at {
                    let (sx, sy) = px(*p);
                    let _ = exec.execute_observed("click", &json!({"x": sx, "y": sy}), None, cfg, false, Some(hub.clone())).await;
                }
                ("type_text", json!({"text": text, "press_enter": enter}))
            }
            Act::Hotkey(k) => ("hotkey", json!({"keys": k})),
            Act::Scroll(d) => ("scroll", json!({"direction": d, "amount": 5})),
            Act::Drag { from, to } => {
                let (a, b) = (px(*from), px(*to));
                ("draw_strokes", json!({"strokes": [[[a.0, a.1], [b.0, b.1]]], "smooth": false}))
            }
        };
        live.write().begin_tool(tool, &args);
        let acted = std::time::Instant::now();
        if let Err(e) = exec.execute_observed(tool, &args, None, cfg, false, Some(hub.clone())).await {
            history.push(format!("(that failed: {e})"));
        }
        match watch.as_ref() {
            Some(w) => {
                w.wait_still(Duration::from_millis(300), Duration::from_millis(2500)).await;
                history.push(format!("(after it, {})", w.summary_since(acted)));
            }
            None => tokio::time::sleep(Duration::from_millis(600)).await,
        }
    }
    (false, format!("Stopped after {MAX_STEPS} steps without finishing. Try a bigger model or a helper provider."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tars_actions() {
        assert_eq!(
            parse("Thought: click Save\nAction: click(start_box='<|box_start|>(500,250)<|box_end|>')"),
            Some(Act::Click { x: 0.5, y: 0.25, double: false, right: false })
        );
        assert_eq!(parse("Action: type(content='hello\\n')"), Some(Act::Type { text: "hello".into(), enter: true, at: None }));
        assert_eq!(parse("Action: hotkey(key='ctrl c')"), Some(Act::Hotkey("ctrl+c".into())));
        assert_eq!(parse("Action: finished(content='done')"), Some(Act::Done("done".into())));
        assert_eq!(parse("Action: click(start_box='[100,200,300,400]')"), Some(Act::Click { x: 0.2, y: 0.3, double: false, right: false }));
    }

    #[test]
    fn parses_showui_and_json() {
        assert_eq!(parse("{'action': 'CLICK', 'value': None, 'position': [0.49, 0.42]}"), Some(Act::Click { x: 0.49, y: 0.42, double: false, right: false }));
        assert_eq!(parse("{'action': 'INPUT', 'value': 'cats', 'position': [0.5, 0.1]}"), Some(Act::Type { text: "cats".into(), enter: false, at: Some((0.5, 0.1)) }));
        assert_eq!(parse(r#"{"action": "click", "coordinate": [250, 750]}"#), Some(Act::Click { x: 0.25, y: 0.75, double: false, right: false }));
        assert!(is_screen_agent("mradermacher/UI-TARS-2B-SFT-GGUF:Q4_K_M"));
        assert!(!is_screen_agent("Qwen/Qwen3-4B-GGUF:Q4_K_M"));
    }
}
