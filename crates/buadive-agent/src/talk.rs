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
}
