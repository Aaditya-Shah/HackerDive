//! Teach mode: the user does a task once while Hacker Dive notes each click (with the button's
//! name, read through UI Automation), each shortcut and the text typed. The notes become a skill
//! that the agent follows later and that can be shared as a plain text file.
//!
//! Hacker Dive's own clicks and key presses are ignored (they are marked as injected), and so are
//! clicks on Hacker Dive's window. Text typed into password fields is never written down.

#[derive(Debug, Clone, PartialEq)]
pub enum Taught {
    Click { window: String, name: String, kind: String, right: bool, fx: f32, fy: f32 },
    Type { window: String, text: String },
    Keys { window: String, combo: String },
}

/// Turn recorded actions into numbered skill steps.
pub fn steps_text(items: &[Taught]) -> String {
    let mut out = String::new();
    let mut n = 0;
    let mut last_window = String::new();
    for it in items {
        let window = match it {
            Taught::Click { window, .. } | Taught::Type { window, .. } | Taught::Keys { window, .. } => window,
        };
        if !window.is_empty() && *window != last_window {
            n += 1;
            out.push_str(&format!("{n}. Switch to the window \"{}\".\n", short(window, 60)));
            last_window = window.clone();
        }
        n += 1;
        let line = match it {
            Taught::Click { name, kind, right, fx, fy, .. } => {
                let verb = if *right { "Right-click" } else { "Click" };
                if name.trim().is_empty() {
                    format!("{verb} at about {:.0}% across and {:.0}% down the window.", fx * 100.0, fy * 100.0)
                } else if kind.is_empty() {
                    format!("{verb} \"{}\".", short(name, 60))
                } else {
                    format!("{verb} the \"{}\" {}.", short(name, 60), kind)
                }
            }
            Taught::Type { text, .. } => format!("Type \"{}\".", text),
            Taught::Keys { combo, .. } => format!("Press {combo}."),
        };
        out.push_str(&format!("{n}. {line}\n"));
    }
    out
}

fn short(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max { s.to_string() } else { s.chars().take(max).collect::<String>() + "…" }
}

#[cfg(windows)]
mod imp {
    use super::Taught;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{channel, Sender};
    use std::sync::Mutex;
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, MapVirtualKeyW, MAPVK_VK_TO_CHAR};
    use windows::Win32::UI::WindowsAndMessaging::*;

    enum Raw {
        Click { x: i32, y: i32, right: bool },
        Char(char),
        Combo(String),
    }

    static TX: Mutex<Option<Sender<Raw>>> = Mutex::new(None);
    static STOP: AtomicBool = AtomicBool::new(false);
    static RUN: Mutex<Option<(std::thread::JoinHandle<()>, std::thread::JoinHandle<Vec<Taught>>)>> = Mutex::new(None);

    fn send(r: Raw) {
        if let Ok(g) = TX.lock() {
            if let Some(tx) = g.as_ref() {
                let _ = tx.send(r);
            }
        }
    }

    fn down(vk: u16) -> bool {
        unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
    }

    unsafe extern "system" fn mouse_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if code >= 0 {
            let m = &*(lp.0 as *const MSLLHOOKSTRUCT);
            let injected = m.flags & 0x1 != 0;
            let msg = wp.0 as u32;
            if !injected && (msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN) {
                send(Raw::Click { x: m.pt.x, y: m.pt.y, right: msg == WM_RBUTTONDOWN });
            }
        }
        CallNextHookEx(HHOOK::default(), code, wp, lp)
    }

    unsafe extern "system" fn key_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if code >= 0 {
            let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
            let injected = k.flags.0 & 0x10 != 0;
            let msg = wp.0 as u32;
            if !injected && (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) {
                let vk = k.vkCode as u16;
                let ctrl = down(0x11);
                let alt = down(0x12);
                let win = down(0x5B) || down(0x5C);
                let shift = down(0x10);
                let is_mod = matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5);
                if !is_mod {
                    let ch = MapVirtualKeyW(vk as u32, MAPVK_VK_TO_CHAR) & 0x7FFF;
                    let name = match vk {
                        0x0D => Some("Enter".to_string()),
                        0x09 => Some("Tab".to_string()),
                        0x1B => Some("Esc".to_string()),
                        0x2E => Some("Delete".to_string()),
                        0x25 => Some("Left".to_string()),
                        0x26 => Some("Up".to_string()),
                        0x27 => Some("Right".to_string()),
                        0x28 => Some("Down".to_string()),
                        0x70..=0x7B => Some(format!("F{}", vk - 0x6F)),
                        _ => None,
                    };
                    if ctrl || alt || win {
                        let key = name.clone().unwrap_or_else(|| char::from_u32(ch).map(|c| c.to_ascii_uppercase().to_string()).unwrap_or_else(|| format!("key {vk}")));
                        let mut combo = Vec::new();
                        if ctrl { combo.push("Ctrl"); }
                        if alt { combo.push("Alt"); }
                        if win { combo.push("Win"); }
                        if shift { combo.push("Shift"); }
                        send(Raw::Combo(format!("{}+{key}", combo.join("+"))));
                    } else if vk == 0x08 {
                        send(Raw::Char('\u{8}'));
                    } else if let Some(n) = name {
                        send(Raw::Combo(n));
                    } else if let Some(c) = char::from_u32(ch).filter(|c| !c.is_control()) {
                        let c = if c.is_ascii_alphabetic() {
                            if shift { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() }
                        } else if shift {
                            match c { '1' => '!', '2' => '@', '3' => '#', '4' => '$', '5' => '%', '6' => '^', '7' => '&', '8' => '*', '9' => '(', '0' => ')', '-' => '_', '=' => '+', '/' => '?', '.' => '>', ',' => '<', ';' => ':', '\'' => '"', o => o }
                        } else { c };
                        send(Raw::Char(c));
                    }
                }
            }
        }
        CallNextHookEx(HHOOK::default(), code, wp, lp)
    }

    fn window_title(hwnd: HWND) -> String {
        let mut buf = [0u16; 256];
        let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    fn sensitive_title(t: &str) -> bool {
        let l = t.to_lowercase();
        ["password", "sign in", "sign-in", "log in", "login", "bank", "credential"].iter().any(|w| l.contains(w))
    }

    pub fn start() -> anyhow::Result<()> {
        let mut run = RUN.lock().unwrap();
        anyhow::ensure!(run.is_none(), "Already recording");
        STOP.store(false, Ordering::SeqCst);
        let (tx, rx) = channel::<Raw>();
        *TX.lock().unwrap() = Some(tx);
        let hooks = std::thread::spawn(|| unsafe {
            let m = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), HINSTANCE::default(), 0);
            let k = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_proc), HINSTANCE::default(), 0);
            let mut msg = MSG::default();
            while !STOP.load(Ordering::SeqCst) {
                while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            if let Ok(h) = m { let _ = UnhookWindowsHookEx(h); }
            if let Ok(h) = k { let _ = UnhookWindowsHookEx(h); }
        });
        let worker = std::thread::spawn(move || {
            let uia: Option<IUIAutomation> = unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()
            };
            let mut out: Vec<Taught> = Vec::new();
            let mut typing = String::new();
            let mut typing_window = String::new();
            let mut secret = false;
            let flush = |out: &mut Vec<Taught>, typing: &mut String, window: &str, secret: bool| {
                if !typing.is_empty() {
                    let text = if secret { "(your password: type it yourself)".to_string() } else { std::mem::take(typing) };
                    typing.clear();
                    out.push(Taught::Type { window: window.to_string(), text });
                }
            };
            while let Ok(r) = rx.recv() {
                let fg = unsafe { GetForegroundWindow() };
                let title = window_title(fg);
                if title.contains("Hacker Dive") || title.contains("HackerDive") {
                    continue;
                }
                match r {
                    Raw::Click { x, y, right } => {
                        flush(&mut out, &mut typing, &typing_window, secret);
                        let (mut name, mut kind, mut pw) = (String::new(), String::new(), false);
                        if let Some(u) = uia.as_ref() {
                            unsafe {
                                if let Ok(el) = u.ElementFromPoint(POINT { x, y }) {
                                    name = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                                    kind = el.CurrentLocalizedControlType().map(|b| b.to_string()).unwrap_or_default();
                                    pw = el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false);
                                }
                            }
                        }
                        secret = pw || sensitive_title(&title);
                        let mut rc = RECT::default();
                        let _ = unsafe { GetWindowRect(fg, &mut rc) };
                        let w = (rc.right - rc.left).max(1) as f32;
                        let h = (rc.bottom - rc.top).max(1) as f32;
                        let fx = ((x - rc.left) as f32 / w).clamp(0.0, 1.0);
                        let fy = ((y - rc.top) as f32 / h).clamp(0.0, 1.0);
                        out.push(Taught::Click { window: title.clone(), name, kind, right, fx, fy });
                    }
                    Raw::Char(c) => {
                        if typing.is_empty() {
                            typing_window = title.clone();
                        }
                        if c == '\u{8}' {
                            typing.pop();
                        } else {
                            typing.push(c);
                        }
                    }
                    Raw::Combo(combo) => {
                        flush(&mut out, &mut typing, &typing_window, secret);
                        out.push(Taught::Keys { window: title.clone(), combo });
                    }
                }
            }
            flush(&mut out, &mut typing, &typing_window, secret);
            out
        });
        *run = Some((hooks, worker));
        Ok(())
    }

    pub fn is_running() -> bool {
        RUN.lock().map(|r| r.is_some()).unwrap_or(false)
    }

    pub fn stop() -> Vec<Taught> {
        let Some((hooks, worker)) = RUN.lock().unwrap().take() else { return Vec::new() };
        STOP.store(true, Ordering::SeqCst);
        let _ = hooks.join();
        *TX.lock().unwrap() = None;
        worker.join().unwrap_or_default()
    }
}

#[cfg(windows)]
pub use imp::{is_running, start, stop};

#[cfg(not(windows))]
pub fn start() -> anyhow::Result<()> {
    anyhow::bail!("Teach mode works on Windows only for now")
}

#[cfg(not(windows))]
pub fn is_running() -> bool {
    false
}

#[cfg(not(windows))]
pub fn stop() -> Vec<Taught> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_readable_steps() {
        let w = "Untitled - Paint".to_string();
        let s = steps_text(&[
            Taught::Click { window: w.clone(), name: "Pencil".into(), kind: "button".into(), right: false, fx: 0.1, fy: 0.1 },
            Taught::Type { window: w.clone(), text: "hello".into() },
            Taught::Keys { window: w, combo: "Ctrl+S".into() },
        ]);
        assert_eq!(s, "1. Switch to the window \"Untitled - Paint\".\n2. Click the \"Pencil\" button.\n3. Type \"hello\".\n4. Press Ctrl+S.\n");
    }
}
