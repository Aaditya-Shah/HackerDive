//! Built-in drawings for Paint that need no model: "draw a house", "draw a star", "draw a cat".
//! Each picture is a set of strokes in a unit square, scaled onto the blank canvas.

use crate::executor::ToolExecutor;
use buadive_core::{AppConfig, SteeringHub};
use serde_json::json;
use std::f32::consts::PI;

type Stroke = Vec<(f32, f32)>;

fn circle(cx: f32, cy: f32, r: f32, n: usize) -> Stroke {
    (0..=n).map(|i| {
        let a = i as f32 / n as f32 * 2.0 * PI;
        (cx + r * a.cos(), cy + r * a.sin())
    }).collect()
}

fn arc(cx: f32, cy: f32, rx: f32, ry: f32, from: f32, to: f32, n: usize) -> Stroke {
    (0..=n).map(|i| {
        let a = (from + (to - from) * i as f32 / n as f32).to_radians();
        (cx + rx * a.cos(), cy + ry * a.sin())
    }).collect()
}

fn poly(pts: &[(f32, f32)], close: bool) -> Stroke {
    let mut v = pts.to_vec();
    if close {
        v.push(pts[0]);
    }
    v
}

fn star(cx: f32, cy: f32, r: f32) -> Stroke {
    let pts: Vec<(f32, f32)> = (0..10).map(|i| {
        let rr = if i % 2 == 0 { r } else { r * 0.42 };
        let a = (-90.0 + i as f32 * 36.0f32).to_radians();
        (cx + rr * a.cos(), cy + rr * a.sin())
    }).collect();
    poly(&pts, true)
}

/// The subject named in a drawing request, if a built-in picture exists for it.
pub fn subject(goal: &str) -> Option<&'static str> {
    let g = goal.to_ascii_lowercase();
    if !(g.contains("draw") || g.contains("sketch") || g.contains("paint a ")) {
        return None;
    }
    const SUBJECTS: &[(&str, &str)] = &[
        ("house", "house"), ("home", "house"), ("smiley", "smiley"), ("smile", "smiley"), ("face", "smiley"),
        ("star", "star"), ("heart", "heart"), ("sun", "sun"), ("tree", "tree"), ("flower", "flower"),
        ("car", "car"), ("mountain", "mountains"), ("boat", "boat"), ("ship", "boat"), ("cat", "cat"),
        ("fish", "fish"), ("moon", "moon"), ("rocket", "rocket"), ("circle", "circle"), ("square", "square"),
        ("triangle", "triangle"), ("cloud", "cloud"),
    ];
    SUBJECTS.iter().find(|(k, _)| g.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == *k || w == format!("{k}s"))).map(|(_, v)| *v)
}

pub fn strokes(subject: &str) -> Vec<Stroke> {
    match subject {
        "house" => vec![
            poly(&[(0.2, 0.45), (0.8, 0.45), (0.8, 0.9), (0.2, 0.9)], true),
            poly(&[(0.12, 0.47), (0.5, 0.12), (0.88, 0.47)], false),
            poly(&[(0.44, 0.9), (0.44, 0.68), (0.56, 0.68), (0.56, 0.9)], false),
            poly(&[(0.27, 0.55), (0.38, 0.55), (0.38, 0.65), (0.27, 0.65)], true),
            poly(&[(0.62, 0.55), (0.73, 0.55), (0.73, 0.65), (0.62, 0.65)], true),
            poly(&[(0.66, 0.3), (0.66, 0.16), (0.74, 0.16), (0.74, 0.37)], false),
        ],
        "smiley" => vec![
            circle(0.5, 0.5, 0.4, 64),
            circle(0.36, 0.4, 0.05, 20),
            circle(0.64, 0.4, 0.05, 20),
            arc(0.5, 0.52, 0.22, 0.18, 20.0, 160.0, 30),
        ],
        "star" => vec![star(0.5, 0.53, 0.42)],
        "heart" => {
            let pts: Vec<(f32, f32)> = (0..=80).map(|i| {
                let t = i as f32 / 80.0 * 2.0 * PI;
                let x = 16.0 * t.sin().powi(3);
                let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
                (0.5 + x / 38.0, 0.48 - y / 38.0)
            }).collect();
            vec![pts]
        }
        "sun" => {
            let mut v = vec![circle(0.5, 0.5, 0.18, 48)];
            for i in 0..12 {
                let a = (i as f32 * 30.0).to_radians();
                v.push(vec![(0.5 + 0.25 * a.cos(), 0.5 + 0.25 * a.sin()), (0.5 + 0.4 * a.cos(), 0.5 + 0.4 * a.sin())]);
            }
            v
        }
        "tree" => vec![
            poly(&[(0.44, 0.92), (0.44, 0.62), (0.56, 0.62), (0.56, 0.92)], false),
            circle(0.5, 0.42, 0.24, 48),
            circle(0.34, 0.55, 0.13, 32),
            circle(0.66, 0.55, 0.13, 32),
        ],
        "flower" => {
            let mut v = vec![circle(0.5, 0.36, 0.07, 24), vec![(0.5, 0.43), (0.5, 0.92)],
                poly(&[(0.5, 0.72), (0.62, 0.62), (0.68, 0.66), (0.5, 0.75)], false)];
            for i in 0..6 {
                let a = (i as f32 * 60.0).to_radians();
                v.push(circle(0.5 + 0.13 * a.cos(), 0.36 + 0.13 * a.sin(), 0.07, 20));
            }
            v
        }
        "car" => vec![
            poly(&[(0.1, 0.65), (0.1, 0.5), (0.3, 0.5), (0.4, 0.35), (0.65, 0.35), (0.75, 0.5), (0.9, 0.52), (0.9, 0.65)], true),
            circle(0.27, 0.68, 0.08, 28),
            circle(0.73, 0.68, 0.08, 28),
            poly(&[(0.42, 0.39), (0.52, 0.39), (0.52, 0.5), (0.35, 0.5)], true),
            poly(&[(0.56, 0.39), (0.63, 0.39), (0.71, 0.5), (0.56, 0.5)], true),
        ],
        "mountains" => vec![
            poly(&[(0.05, 0.85), (0.35, 0.3), (0.55, 0.65), (0.7, 0.42), (0.95, 0.85)], true),
            poly(&[(0.27, 0.45), (0.35, 0.3), (0.43, 0.45), (0.37, 0.42), (0.33, 0.47)], false),
            circle(0.82, 0.2, 0.07, 28),
        ],
        "boat" => vec![
            poly(&[(0.15, 0.62), (0.85, 0.62), (0.72, 0.78), (0.28, 0.78)], true),
            vec![(0.5, 0.62), (0.5, 0.15)],
            poly(&[(0.5, 0.18), (0.78, 0.56), (0.5, 0.56)], false),
            arc(0.3, 0.86, 0.12, 0.03, 180.0, 360.0, 16),
            arc(0.65, 0.86, 0.12, 0.03, 180.0, 360.0, 16),
        ],
        "cat" => vec![
            circle(0.5, 0.52, 0.3, 64),
            poly(&[(0.27, 0.36), (0.25, 0.12), (0.43, 0.25)], false),
            poly(&[(0.73, 0.36), (0.75, 0.12), (0.57, 0.25)], false),
            circle(0.4, 0.47, 0.04, 16),
            circle(0.6, 0.47, 0.04, 16),
            poly(&[(0.47, 0.57), (0.53, 0.57), (0.5, 0.61)], true),
            arc(0.46, 0.62, 0.04, 0.04, 0.0, 180.0, 12),
            arc(0.54, 0.62, 0.04, 0.04, 0.0, 180.0, 12),
            vec![(0.3, 0.58), (0.1, 0.55)], vec![(0.3, 0.62), (0.1, 0.66)],
            vec![(0.7, 0.58), (0.9, 0.55)], vec![(0.7, 0.62), (0.9, 0.66)],
        ],
        "fish" => vec![
            arc(0.45, 0.5, 0.3, 0.18, 0.0, 360.0, 60),
            poly(&[(0.74, 0.5), (0.92, 0.35), (0.92, 0.65)], true),
            circle(0.3, 0.46, 0.03, 12),
        ],
        "moon" => vec![arc(0.5, 0.5, 0.35, 0.35, 60.0, 300.0, 50), arc(0.62, 0.5, 0.27, 0.3, 105.0, 255.0, 40)],
        "rocket" => vec![
            poly(&[(0.42, 0.75), (0.42, 0.35), (0.5, 0.12), (0.58, 0.35), (0.58, 0.75)], true),
            poly(&[(0.42, 0.6), (0.3, 0.8), (0.42, 0.75)], false),
            poly(&[(0.58, 0.6), (0.7, 0.8), (0.58, 0.75)], false),
            circle(0.5, 0.42, 0.04, 16),
            poly(&[(0.45, 0.76), (0.5, 0.92), (0.55, 0.76)], false),
        ],
        "circle" => vec![circle(0.5, 0.5, 0.4, 72)],
        "square" => vec![poly(&[(0.15, 0.15), (0.85, 0.15), (0.85, 0.85), (0.15, 0.85)], true)],
        "triangle" => vec![poly(&[(0.5, 0.12), (0.88, 0.85), (0.12, 0.85)], true)],
        "cloud" => vec![
            arc(0.32, 0.58, 0.14, 0.14, 90.0, 270.0, 20),
            arc(0.45, 0.45, 0.16, 0.16, 180.0, 330.0, 20),
            arc(0.65, 0.48, 0.17, 0.17, 210.0, 400.0, 24),
            vec![(0.32, 0.72), (0.7, 0.72)],
        ],
        _ => Vec::new(),
    }
}

/// Maps unit strokes into the canvas rectangle, square and centred, with a margin.
pub fn place(strokes: &[Stroke], rect: [i32; 4]) -> Vec<Vec<[i32; 2]>> {
    let [l, t, r, b] = rect;
    let side = ((r - l).min(b - t) as f32 * 0.82).max(40.0);
    let ox = (l + r) as f32 / 2.0 - side / 2.0;
    let oy = (t + b) as f32 / 2.0 - side / 2.0;
    strokes
        .iter()
        .map(|s| s.iter().map(|(x, y)| [(ox + x * side).round() as i32, (oy + y * side).round() as i32]).collect())
        .collect()
}

/// Draws a built-in picture in Paint (opening Paint first if needed). Returns a summary, or
/// None when the request isn't a drawing this can do.
pub async fn try_draw(exec: &ToolExecutor, goal: &str, cfg: &AppConfig, hub: Option<SteeringHub>) -> Option<String> {
    let subject = subject(goal)?;
    let mut snap = exec.uia.snapshot_foreground(90).await.ok();
    let in_paint = |s: &Option<buadive_uia::UiSnapshot>| {
        s.as_ref().is_some_and(|s| s.window.process_name.eq_ignore_ascii_case("mspaint.exe"))
    };
    if !in_paint(&snap) {
        exec.execute_observed("open_app", &json!({"app": "Paint"}), snap.as_ref(), cfg, false, hub.clone()).await.ok()?;
        for _ in 0..20 {
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            snap = exec.uia.snapshot_foreground(90).await.ok();
            if in_paint(&snap) {
                break;
            }
        }
        if !in_paint(&snap) {
            return None;
        }
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    }
    let _ = exec.execute_observed("click", &json!({"name": "Pencil"}), snap.as_ref(), cfg, false, hub.clone()).await;
    let shot = buadive_cursor::capture_screenshot(buadive_cursor::ScreenResolution::P360, buadive_cursor::ScreenshotScope::Window, &[]).ok()?;
    let rect = shot.blank_paper().unwrap_or_else(|| {
        // No white canvas found: use the middle of the window.
        let (l, t, w, h) = (shot.orig_left, shot.orig_top, shot.orig_width, shot.orig_height);
        [l + w / 4, t + h / 3, l + w * 3 / 4, t + h * 5 / 6]
    });
    let placed = place(&strokes(subject), rect);
    let args = json!({"strokes": placed, "smooth": false});
    exec.execute_observed("draw_strokes", &args, snap.as_ref(), cfg, false, hub).await.ok()?;
    Some(format!("Drew a {subject} in Paint with the built-in drawing tool (no model needed)."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_subjects_and_places_strokes() {
        assert_eq!(subject("Open Paint and draw a house with a red roof"), Some("house"));
        assert_eq!(subject("draw two stars"), Some("star"));
        assert_eq!(subject("open youtube"), None);
        assert_eq!(subject("draw a dragon"), None);
        for s in ["house", "smiley", "star", "heart", "sun", "tree", "flower", "car", "mountains", "boat", "cat", "fish", "moon", "rocket", "circle", "square", "triangle", "cloud"] {
            let st = strokes(s);
            assert!(!st.is_empty(), "{s}");
            for p in place(&st, [100, 100, 900, 700]).iter().flatten() {
                assert!(p[0] >= 100 && p[0] <= 900 && p[1] >= 100 && p[1] <= 700, "{s} out of canvas: {p:?}");
            }
        }
    }
}
