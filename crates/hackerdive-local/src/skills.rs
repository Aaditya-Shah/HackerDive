//! Skills: short how-to notes for an app or website (menu paths, shortcuts, scripts) kept as
//! Markdown files on this PC. A skill is added to the model's instructions when a task names
//! one of its keywords, so even a small model knows where Blender's Scripting tab is.
//!
//! File format:
//! ```text
//! ---
//! name: Blender
//! keywords: blender, 3d model, render
//! source: learned from docs.blender.org
//! ---
//! (steps, shortcuts, scripts)
//! ```

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// The most skill text added to one prompt; small local models have little room.
pub const PROMPT_BUDGET: usize = 2_800;

#[derive(Debug, Clone, PartialEq)]
pub struct Skill {
    pub name: String,
    pub keywords: Vec<String>,
    pub source: String,
    pub body: String,
    pub path: PathBuf,
}

impl Skill {
    pub fn matches(&self, goal_lower: &str) -> bool {
        self.keywords.iter().any(|k| !k.is_empty() && contains_word(goal_lower, k))
    }
}

fn contains_word(hay: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(i) = hay[start..].find(needle) {
        let a = start + i;
        let b = a + needle.len();
        let before = hay[..a].chars().last().map_or(true, |c| !c.is_alphanumeric());
        let after = hay[b..].chars().next().map_or(true, |c| !c.is_alphanumeric());
        if before && after {
            return true;
        }
        start = b;
    }
    false
}

pub fn root() -> PathBuf {
    if let Some(custom) = std::env::var_os("HACKERDIVE_SKILLS_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(custom);
    }
    buadive_core::paths::local_data_root()
        .unwrap_or_else(std::env::temp_dir)
        .join(crate::DATA_FOLDER)
        .join("skills")
}

pub fn parse(text: &str, path: &Path) -> Skill {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("skill").replace('-', " ");
    let mut name = stem;
    let mut keywords = Vec::new();
    let mut source = String::new();
    let mut body = text;
    if let Some(rest) = text.strip_prefix("---") {
        if let Some(end) = rest.find("\n---") {
            for line in rest[..end].lines() {
                if let Some((k, v)) = line.split_once(':') {
                    let v = v.trim();
                    match k.trim().to_ascii_lowercase().as_str() {
                        "name" => name = v.to_string(),
                        "keywords" => keywords = v.split(',').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect(),
                        "source" => source = v.to_string(),
                        _ => {}
                    }
                }
            }
            body = rest[end + 4..].trim_start_matches(['-', '\r', '\n']);
        }
    }
    if keywords.is_empty() {
        keywords.push(name.to_lowercase());
    }
    Skill { name, keywords, source, body: body.trim().to_string(), path: path.to_path_buf() }
}

pub fn list() -> Vec<Skill> {
    list_in(&root())
}

pub fn list_in(dir: &Path) -> Vec<Skill> {
    let mut out: Vec<Skill> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("md")))
        .filter_map(|p| std::fs::read_to_string(&p).ok().map(|t| parse(&t, &p)))
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

fn slug(name: &str) -> String {
    let s: String = name.trim().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if s.is_empty() { "skill".into() } else { s.chars().take(48).collect() }
}

pub fn render(name: &str, keywords: &[String], source: &str, body: &str) -> String {
    format!("---\nname: {}\nkeywords: {}\nsource: {}\n---\n\n{}\n", name.trim(), keywords.join(", "), source.trim(), body.trim())
}

pub fn save(name: &str, keywords: &[String], source: &str, body: &str) -> Result<PathBuf> {
    save_in(&root(), name, keywords, source, body)
}

pub fn save_in(dir: &Path, name: &str, keywords: &[String], source: &str, body: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(dir).with_context(|| format!("Couldn't create {}", dir.display()))?;
    let path = dir.join(format!("{}.md", slug(name)));
    let mut kw: Vec<String> = keywords.iter().map(|k| k.trim().to_lowercase()).filter(|k| !k.is_empty()).collect();
    if kw.is_empty() {
        kw.push(name.trim().to_lowercase());
    }
    std::fs::write(&path, render(name, &kw, source, body)).with_context(|| format!("Couldn't write {}", path.display()))?;
    Ok(path)
}

pub fn delete(path: &Path) -> Result<()> {
    // Only files inside the skills folder can be removed from here.
    let dir = root();
    anyhow::ensure!(path.starts_with(&dir), "That file isn't in the skills folder");
    std::fs::remove_file(path).with_context(|| format!("Couldn't delete {}", path.display()))
}

/// Skill text for a goal, ready to add to a system prompt ("" when nothing matches).
pub fn for_goal(goal: &str) -> String {
    for_goal_in(&list(), goal)
}

pub fn for_goal_in(skills: &[Skill], goal: &str) -> String {
    let low = goal.to_lowercase();
    let mut out = String::new();
    for s in skills.iter().filter(|s| s.matches(&low)) {
        let room = PROMPT_BUDGET.saturating_sub(out.len());
        if room < 200 {
            break;
        }
        let mut body: String = s.body.chars().take(room.saturating_sub(s.name.len() + 20)).collect();
        if body.len() < s.body.len() {
            body.push_str("\n…");
        }
        out.push_str(&format!("\n\n### Skill: {}\n{}", s.name, body));
    }
    if out.is_empty() {
        out
    } else {
        format!("\n\n## Skills for this task (saved how-to notes; follow them when they fit)\n{}", out.trim_start())
    }
}

/// Apps and sites a goal mentions that have no skill yet, from a list of well-known names.
pub fn unknown_tools(goal: &str, skills: &[Skill]) -> Vec<&'static str> {
    const KNOWN: &[&str] = &[
        "blender", "autocad", "freecad", "fusion 360", "solidworks", "sketchup", "tinkercad", "photoshop", "gimp",
        "illustrator", "inkscape", "figma", "canva", "premiere", "davinci resolve", "obs", "excel", "word",
        "powerpoint", "youtube studio", "google flow", "kdenlive", "unity", "unreal", "visual studio code", "krita",
    ];
    let low = goal.to_lowercase();
    KNOWN
        .iter()
        .copied()
        .filter(|t| contains_word(&low, t) && !skills.iter().any(|s| s.matches(t)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_list_match_delete_shape() {
        let dir = std::env::temp_dir().join(format!("hd-skills-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = save_in(&dir, "Blender", &["blender".into(), "3d model".into()], "docs.blender.org", "Press F3 to search.").unwrap();
        let all = list_in(&dir);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].name, "Blender");
        assert_eq!(all[0].body, "Press F3 to search.");
        let txt = for_goal_in(&all, "make a 3D model of a cup in Blender");
        assert!(txt.contains("Skill: Blender") && txt.contains("F3"));
        assert!(for_goal_in(&all, "open paint").is_empty());
        assert!(!all[0].matches("blenderbot"));
        assert_eq!(unknown_tools("model a cup in blender then open autocad", &all), vec!["autocad"]);
        std::fs::remove_file(p).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
