//! Live screen watching. While a task runs, the active window is captured several times a
//! second at low resolution and compared with the last frame, so the agent knows when the
//! screen changed, where, and when it has settled. The agent then waits for the screen to be
//! still before it looks, instead of sleeping a fixed time, and the model is told what moved
//! since its last step ("a dialog appeared in the middle, still for 0.6 s").
//!
//! The frames stay in memory and are thrown away; nothing is recorded to disk.

use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Size of the grid each frame is reduced to before comparing.
pub const GRID_W: usize = 48;
pub const GRID_H: usize = 27;
/// A cell counts as changed when its brightness moves more than this (0-255).
const CELL_DELTA: u8 = 14;
/// Changes smaller than this share of the grid (a blinking cursor, a clock) are ignored.
const MIN_SHARE: f32 = 0.004;

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub at: Instant,
    /// Changed area as fractions of the window: left, top, right, bottom.
    pub bbox: (f32, f32, f32, f32),
    /// Share of the window that changed, 0-1.
    pub share: f32,
}

/// Reduce a BGRA frame to a small grid of average brightness values.
pub fn to_grid(bgra: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut sum = vec![0u32; GRID_W * GRID_H];
    let mut cnt = vec![0u32; GRID_W * GRID_H];
    if width == 0 || height == 0 || bgra.len() < width * height * 4 {
        return vec![0; GRID_W * GRID_H];
    }
    for y in 0..height {
        let gy = y * GRID_H / height;
        let row = &bgra[y * width * 4..(y + 1) * width * 4];
        for x in 0..width {
            let gx = x * GRID_W / width;
            let p = &row[x * 4..x * 4 + 4];
            // BGRA -> luma (integer Rec.601).
            let l = (p[2] as u32 * 299 + p[1] as u32 * 587 + p[0] as u32 * 114) / 1000;
            let i = gy * GRID_W + gx;
            sum[i] += l;
            cnt[i] += 1;
        }
    }
    sum.iter().zip(&cnt).map(|(s, c)| if *c == 0 { 0 } else { (s / c) as u8 }).collect()
}

/// Compare two grids. Returns the changed area and share, or None when nothing real moved.
pub fn diff(prev: &[u8], curr: &[u8]) -> Option<((f32, f32, f32, f32), f32)> {
    if prev.len() != curr.len() || prev.is_empty() {
        return None;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (GRID_W, GRID_H, 0usize, 0usize);
    let mut n = 0usize;
    for (i, (a, b)) in prev.iter().zip(curr).enumerate() {
        if a.abs_diff(*b) > CELL_DELTA {
            let (x, y) = (i % GRID_W, i / GRID_W);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            n += 1;
        }
    }
    let share = n as f32 / prev.len() as f32;
    if n == 0 || share < MIN_SHARE {
        return None;
    }
    Some((
        (x0 as f32 / GRID_W as f32, y0 as f32 / GRID_H as f32, (x1 + 1) as f32 / GRID_W as f32, (y1 + 1) as f32 / GRID_H as f32),
        share,
    ))
}

/// Plain name for where a change happened, in a 3x3 layout of the window.
pub fn place(b: (f32, f32, f32, f32)) -> &'static str {
    if b.2 - b.0 > 0.75 && b.3 - b.1 > 0.75 {
        return "across the whole window";
    }
    let cx = (b.0 + b.2) / 2.0;
    let cy = (b.1 + b.3) / 2.0;
    match ((cy * 3.0).min(2.0) as u8, (cx * 3.0).min(2.0) as u8) {
        (0, 0) => "top left",
        (0, 1) => "top",
        (0, _) => "top right",
        (1, 0) => "left side",
        (1, 1) => "middle",
        (1, _) => "right side",
        (_, 0) => "bottom left",
        (_, 1) => "bottom",
        _ => "bottom right",
    }
}

/// One line for the model about what moved since `since`.
pub fn summarize(changes: &[Change], since: Instant, now: Instant, last_change: Option<Instant>) -> String {
    let recent: Vec<&Change> = changes.iter().filter(|c| c.at >= since).collect();
    if recent.is_empty() {
        return "no visible change since your last step".into();
    }
    let biggest = recent.iter().max_by(|a, b| a.share.total_cmp(&b.share)).unwrap();
    let still = last_change.map(|t| now.saturating_duration_since(t).as_secs_f32()).unwrap_or(0.0);
    format!(
        "the screen changed {} time{} since your last step; the largest change was in the {} ({:.0}% of the window); still for {:.1} s now",
        recent.len(),
        if recent.len() == 1 { "" } else { "s" },
        place(biggest.bbox),
        (biggest.share * 100.0).max(1.0),
        still
    )
}

struct State {
    grid: Vec<u8>,
    last_change: Option<Instant>,
    changes: VecDeque<Change>,
    frames: u64,
}

/// A background watcher of the active window. Stops when dropped.
pub struct LiveWatch {
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
}

impl LiveWatch {
    pub fn start(fps: u32) -> Self {
        let state = Arc::new(Mutex::new(State { grid: Vec::new(), last_change: None, changes: VecDeque::new(), frames: 0 }));
        let stop = Arc::new(AtomicBool::new(false));
        let (st, sp) = (state.clone(), stop.clone());
        let period = Duration::from_millis(1000 / fps.clamp(1, 15) as u64);
        std::thread::Builder::new()
            .name("hd-live-watch".into())
            .spawn(move || {
                while !sp.load(Ordering::Relaxed) {
                    let t0 = Instant::now();
                    if let Ok(f) = buadive_cursor::capture_raw_bgra_frame(buadive_cursor::ScreenResolution::P144, buadive_cursor::ScreenshotScope::Window) {
                        let grid = to_grid(&f.bgra, f.width as usize, f.height as usize);
                        let mut s = st.lock();
                        if let Some((bbox, share)) = diff(&s.grid, &grid) {
                            let at = Instant::now();
                            s.last_change = Some(at);
                            s.changes.push_back(Change { at, bbox, share });
                            while s.changes.len() > 64 {
                                s.changes.pop_front();
                            }
                        }
                        s.grid = grid;
                        s.frames += 1;
                    }
                    std::thread::sleep(period.saturating_sub(t0.elapsed()));
                }
            })
            .ok();
        Self { state, stop }
    }

    /// Wait until the window has been still for `quiet`, at most `max`. Returns how long it waited.
    pub async fn wait_still(&self, quiet: Duration, max: Duration) -> Duration {
        let t0 = Instant::now();
        loop {
            let still_for = self.state.lock().last_change.map(|t| t.elapsed()).unwrap_or(Duration::MAX);
            if still_for >= quiet || t0.elapsed() >= max {
                return t0.elapsed();
            }
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
    }

    pub fn summary_since(&self, since: Instant) -> String {
        let s = self.state.lock();
        let list: Vec<Change> = s.changes.iter().cloned().collect();
        summarize(&list, since, Instant::now(), s.last_change)
    }

    pub fn frames(&self) -> u64 {
        self.state.lock().frames
    }
}

impl Drop for LiveWatch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: usize, h: usize, rect: Option<(usize, usize, usize, usize)>) -> Vec<u8> {
        let mut v = vec![30u8; w * h * 4];
        if let Some((x0, y0, x1, y1)) = rect {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * w + x) * 4;
                    v[i] = 240;
                    v[i + 1] = 240;
                    v[i + 2] = 240;
                }
            }
        }
        v
    }

    #[test]
    fn finds_a_new_dialog_in_the_middle() {
        let (w, h) = (256, 144);
        let a = to_grid(&frame(w, h, None), w, h);
        let b = to_grid(&frame(w, h, Some((96, 50, 160, 95))), w, h);
        let (bbox, share) = diff(&a, &b).expect("change");
        assert_eq!(place(bbox), "middle");
        assert!(share > 0.05 && share < 0.2, "{share}");
    }

    #[test]
    fn ignores_a_blinking_cursor() {
        let (w, h) = (256, 144);
        let a = to_grid(&frame(w, h, None), w, h);
        let b = to_grid(&frame(w, h, Some((10, 10, 12, 16))), w, h);
        assert!(diff(&a, &b).is_none());
        assert!(diff(&a, &a).is_none());
    }

    #[test]
    fn summary_reads_plainly() {
        let t = Instant::now();
        let ch = vec![Change { at: t, bbox: (0.7, 0.0, 1.0, 0.3), share: 0.08 }];
        let s = summarize(&ch, t, t + Duration::from_millis(600), Some(t));
        assert!(s.contains("top right") && s.contains("0.6 s"), "{s}");
        assert_eq!(summarize(&[], t, t, None), "no visible change since your last step");
    }
}
