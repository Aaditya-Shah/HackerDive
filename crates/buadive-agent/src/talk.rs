//! Talk back: speak a short result out loud with the voice built into Windows.

use std::sync::atomic::{AtomicBool, Ordering};

static ON: AtomicBool = AtomicBool::new(false);

pub fn set_enabled(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// Keep it to a couple of sentences so it never talks over the next task for long.
fn short(text: &str) -> String {
    let clean: String = text.chars().filter(|c| !matches!(c, '*' | '`' | '#' | '_')).collect();
    let mut out = String::new();
    for s in clean.split_inclusive(['.', '!', '?', '\n']) {
        if out.len() + s.len() > 240 {
            break;
        }
        out.push_str(s);
    }
    if out.trim().is_empty() {
        out = clean.chars().take(240).collect();
    }
    out.trim().to_string()
}

/// True when a line is app plumbing rather than something a person wants read aloud.
fn technical(line: &str) -> bool {
    let low = line.to_lowercase();
    const WORDS: &[&str] = &[
        "http", "://", "error", "offline", "internet", "network", "provider", "engine", "model", "token",
        "timeout", "timed out", "retry", "status", "json", "uia", "hwnd", "trace", "{", "}", "429", "500", "api",
    ];
    if WORDS.iter().any(|w| low.contains(w)) {
        return true;
    }
    // Timings like "1234ms", "0.8 s", "(450 ms)".
    let b = low.as_bytes();
    for i in 0..b.len() {
        if b[i].is_ascii_digit() {
            let rest = low[i..].trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ' ');
            if rest.starts_with("ms") || rest.starts_with("sec") {
                return true;
            }
        }
    }
    false
}

/// Speak the end of a task: the plain result when it worked, a short plain line when it didn't.
pub fn say_result(success: bool, summary: &str) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    let kept: Vec<&str> = summary.lines().map(str::trim).filter(|l| !l.is_empty() && !technical(l)).collect();
    let text = kept.join(" ");
    let line = short(&text);
    let line = if line.split_whitespace().count() >= 2 {
        line
    } else if success {
        "Done.".to_string()
    } else {
        "I couldn't finish that. The details are on screen.".to_string()
    };
    speak(line);
}

pub fn say(text: &str) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    let line = short(text);
    if line.is_empty() {
        return;
    }
    speak(line);
}

#[cfg(windows)]
fn speak(line: String) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // The text goes in through an environment variable, never into the command itself.
    std::thread::spawn(move || {
        let _ = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.Rate = 1; $s.Speak($env:HD_SAY)",
            ])
            .env("HD_SAY", line)
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    });
}

#[cfg(target_os = "macos")]
fn speak(line: String) {
    std::thread::spawn(move || {
        let _ = std::process::Command::new("say").arg("--").arg(line).status();
    });
}

#[cfg(not(any(windows, target_os = "macos")))]
fn speak(_line: String) {}

#[cfg(test)]
mod tests {
    #[test]
    fn keeps_it_short() {
        let s = super::short("**Done.** I drew a cat in Paint. It has whiskers. ".repeat(20).as_str());
        assert!(s.len() <= 240 && s.starts_with("Done."));
    }

    #[test]
    fn drops_plumbing() {
        assert!(super::technical("Done (1234ms): opened Paint"));
        assert!(super::technical("Internet looks slow, retrying"));
        assert!(!super::technical("I drew a cat in Paint."));
    }
}
