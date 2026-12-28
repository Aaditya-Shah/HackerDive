//! Hugging Face Hub client: search models, list a repo's GGUF files and group them into
//! downloadable variants (one per quantization, split files joined, vision projector found).

use crate::gguf_name::{is_mmproj, params_billion, quant_of, quant_quality, split_part};
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const HUB: &str = "https://huggingface.co";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchHit {
    pub id: String,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub likes: u64,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub pipeline_tag: Option<String>,
    #[serde(default, deserialize_with = "gated_flag")]
    pub gated: bool,
}

impl SearchHit {
    pub fn has_gguf(&self) -> bool {
        self.tags.iter().any(|t| t.eq_ignore_ascii_case("gguf"))
    }
    pub fn looks_vision(&self) -> bool {
        let id = self.id.to_ascii_lowercase();
        self.pipeline_tag.as_deref() == Some("image-text-to-text")
            || self.tags.iter().any(|t| t == "image-text-to-text" || t == "vision" || t == "multimodal")
            || ["-vl", "vl-", "vision", "llava", "gemma-3", "gemma3", "smolvlm", "pixtral", "minicpm-v", "internvl", "moondream"]
                .iter()
                .any(|k| id.contains(k))
    }
    pub fn params_b(&self) -> Option<f32> {
        params_billion(self.id.rsplit('/').next().unwrap_or(&self.id))
    }
}

/// The Hub sends `gated` as `false`, `"auto"` or `"manual"`.
fn gated_flag<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<bool, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(match v {
        serde_json::Value::Bool(b) => b,
        serde_json::Value::String(s) => !s.is_empty() && s != "false",
        _ => false,
    })
}

#[derive(Debug, Clone, Deserialize)]
struct TreeEntry {
    #[serde(rename = "type")]
    kind: String,
    path: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    lfs: Option<LfsInfo>,
}

#[derive(Debug, Clone, Deserialize)]
struct LfsInfo {
    oid: String,
    size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RemoteFile {
    pub path: String,
    pub size: u64,
    /// SHA-256 from the Hub's LFS pointer; checked after download.
    pub sha256: Option<String>,
}

/// One downloadable build of a model, e.g. the Q4_K_M quantization.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Variant {
    pub quant: String,
    pub name: String,
    /// All parts in order (one entry unless the model is split).
    pub parts: Vec<RemoteFile>,
    pub size: u64,
}

impl Variant {
    pub fn quality(&self) -> u8 {
        quant_quality(&self.quant)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct RepoFiles {
    pub repo: String,
    pub variants: Vec<Variant>,
    /// Vision projectors, best first.
    pub mmprojs: Vec<RemoteFile>,
    /// Weight files in other formats (safetensors etc.), to explain why nothing can be run.
    pub other_weights: usize,
    pub params_b: Option<f32>,
}

impl RepoFiles {
    pub fn is_vision(&self) -> bool {
        !self.mmprojs.is_empty()
    }
    pub fn best_mmproj(&self) -> Option<&RemoteFile> {
        self.mmprojs.first()
    }
}

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(concat!("HackerDive/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .pool_idle_timeout(Duration::from_secs(60))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

fn with_token(req: reqwest::RequestBuilder, token: &str) -> reqwest::RequestBuilder {
    if token.trim().is_empty() { req } else { req.bearer_auth(token.trim()) }
}

/// Searches the Hub. With `gguf_only` the list holds only repos that can run right away.
pub async fn search(http: &reqwest::Client, query: &str, gguf_only: bool, token: &str) -> Result<Vec<SearchHit>> {
    let mut url = reqwest::Url::parse(&format!("{HUB}/api/models"))?;
    {
        let mut q = url.query_pairs_mut();
        if !query.trim().is_empty() {
            q.append_pair("search", query.trim());
        }
        if gguf_only {
            q.append_pair("filter", "gguf");
        } else {
            q.append_pair("pipeline_tag", "text-generation");
        }
        q.append_pair("sort", "downloads");
        q.append_pair("direction", "-1");
        q.append_pair("limit", "40");
        for f in ["downloads", "likes", "tags", "pipeline_tag", "gated"] {
            q.append_pair("expand[]", f);
        }
    }
    let resp = with_token(http.get(url), token).send().await.context("Couldn't reach Hugging Face")?;
    if !resp.status().is_success() {
        return Err(anyhow!("Hugging Face search failed ({})", resp.status()));
    }
    let mut hits: Vec<SearchHit> = resp.json().await.context("Hugging Face sent an unexpected reply")?;
    if !gguf_only && !query.trim().is_empty() {
        // Plain search can miss text+vision models; keep whatever came back.
        hits.truncate(40);
    }
    Ok(hits)
}

/// Normalizes what a person pastes: a repo id, a hf.co URL or a `repo:quant` reference.
pub fn parse_repo_ref(input: &str) -> Option<(String, Option<String>)> {
    let mut s = input.trim().trim_end_matches('/').to_string();
    for prefix in ["https://huggingface.co/", "http://huggingface.co/", "https://hf.co/", "hf.co/", "huggingface.co/", "hf://"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_string();
        }
    }
    let (repo_part, quant) = match s.split_once(':') {
        Some((r, q)) if !q.is_empty() && !q.contains('/') => (r.to_string(), Some(q.to_ascii_uppercase())),
        _ => (s.clone(), None),
    };
    let mut segs = repo_part.split('/').filter(|p| !p.is_empty());
    let owner = segs.next()?;
    let name = segs.next()?;
    let valid = |p: &str| p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    (valid(owner) && valid(name)).then(|| (format!("{owner}/{name}"), quant))
}

/// Lists a repo's files and groups the GGUF ones into variants.
pub async fn repo_files(http: &reqwest::Client, repo: &str, token: &str) -> Result<RepoFiles> {
    let mut entries: Vec<TreeEntry> = Vec::new();
    let mut next = Some(format!("{HUB}/api/models/{repo}/tree/main?recursive=true&expand=false"));
    let mut pages = 0;
    while let Some(url) = next.take() {
        pages += 1;
        let resp = with_token(http.get(&url), token).send().await.context("Couldn't reach Hugging Face")?;
        match resp.status().as_u16() {
            200 => {}
            401 | 403 => {
                return Err(anyhow!(
                    "This model is gated. Accept its terms on huggingface.co, then add your Hugging Face token in Models → Settings."
                ))
            }
            404 => return Err(anyhow!("Hugging Face has no public model called {repo}.")),
            code => return Err(anyhow!("Hugging Face answered {code} for {repo}.")),
        }
        next = resp
            .headers()
            .get(reqwest::header::LINK)
            .and_then(|v| v.to_str().ok())
            .and_then(next_link);
        let page: Vec<TreeEntry> = resp.json().await.context("Hugging Face sent an unexpected file list")?;
        entries.extend(page);
        if pages > 20 {
            break;
        }
    }
    Ok(group_files(repo, entries))
}

fn next_link(header: &str) -> Option<String> {
    header.split(',').find_map(|part| {
        let part = part.trim();
        if !part.contains("rel=\"next\"") {
            return None;
        }
        let start = part.find('<')? + 1;
        let end = part.find('>')?;
        Some(part[start..end].to_string())
    })
}

fn group_files(repo: &str, entries: Vec<TreeEntry>) -> RepoFiles {
    use std::collections::BTreeMap;
    let mut groups: BTreeMap<String, Vec<(u32, RemoteFile)>> = BTreeMap::new();
    let mut mmprojs = Vec::new();
    let mut other_weights = 0;
    for e in entries {
        if e.kind != "file" {
            continue;
        }
        let lower = e.path.to_ascii_lowercase();
        if lower.ends_with(".safetensors") || lower.ends_with(".bin") && lower.contains("model") || lower.ends_with(".pt") {
            other_weights += 1;
        }
        if !lower.ends_with(".gguf") {
            continue;
        }
        let file = RemoteFile {
            path: e.path.clone(),
            size: e.lfs.as_ref().map(|l| l.size).unwrap_or(e.size),
            sha256: e.lfs.as_ref().map(|l| l.oid.clone()).filter(|o| o.len() == 64),
        };
        if is_mmproj(&e.path) {
            mmprojs.push(file);
            continue;
        }
        let (stem, part) = split_part(&e.path);
        groups.entry(stem).or_default().push((part.map(|p| p.0).unwrap_or(1), file));
    }
    let mut variants: Vec<Variant> = groups
        .into_iter()
        .map(|(stem, mut parts)| {
            parts.sort_by_key(|p| p.0);
            let parts: Vec<RemoteFile> = parts.into_iter().map(|p| p.1).collect();
            let size = parts.iter().map(|p| p.size).sum();
            let name = stem.rsplit('/').next().unwrap_or(&stem).to_string();
            let quant = quant_of(&parts[0].path).unwrap_or_else(|| "GGUF".into());
            Variant { quant, name, parts, size }
        })
        .collect();
    variants.sort_by(|a, b| a.size.cmp(&b.size));
    mmprojs.sort_by_key(|f| {
        let q = quant_of(&f.path).unwrap_or_default();
        match q.as_str() {
            "F16" | "FP16" => 0,
            "BF16" => 1,
            "Q8_0" => 2,
            "F32" | "FP32" => 3,
            _ => 4,
        }
    });
    let params_b = params_billion(repo.rsplit('/').next().unwrap_or(repo))
        .or_else(|| variants.first().and_then(|v| params_billion(&v.name)));
    RepoFiles { repo: repo.to_string(), variants, mmprojs, other_weights, params_b }
}

/// Download URL for one file.
pub fn resolve_url(repo: &str, path: &str) -> String {
    let encoded: Vec<String> = path.split('/').map(encode_segment).collect();
    format!("{HUB}/{repo}/resolve/main/{}?download=true", encoded.join("/"))
}

fn encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Picks the variant to suggest: the highest quality that runs well, preferring Q4_K_M-class files.
pub fn recommend<'a>(files: &'a RepoFiles, hw: &crate::hardware::Hardware) -> Option<&'a Variant> {
    let mmproj = files.best_mmproj().map(|m| m.size).unwrap_or(0);
    let mut best: Option<(&Variant, (u8, u8))> = None;
    for v in &files.variants {
        let fit = crate::fit::estimate(hw, v.size, mmproj, files.params_b);
        if !fit.level.runs() {
            continue;
        }
        // Prefer good fit first, then quality: up to Q6 on a GPU, up to Q4_K_M on the CPU where
        // smaller files answer faster. Ties keep the smaller file (variants are sorted by size).
        let cap = if fit.level.rank() >= crate::fit::FitLevel::Mixed.rank() { 85 } else { 72 };
        let quality = v.quality().min(cap);
        let score = (fit.level.rank(), quality);
        if best.map_or(true, |(_, s)| score > s) {
            best = Some((v, score));
        }
    }
    best.map(|b| b.0).or_else(|| files.variants.first())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> Vec<TreeEntry> {
        serde_json::from_str(
            r#"[
            {"type":"file","oid":"a","size":1519,"path":".gitattributes"},
            {"type":"file","oid":"b","size":135,"path":"Qwen2.5-VL-3B-Instruct-Q4_K_M.gguf","lfs":{"oid":"1111111111111111111111111111111111111111111111111111111111111111","size":1929903264,"pointerSize":135}},
            {"type":"file","oid":"c","size":135,"path":"Qwen2.5-VL-3B-Instruct-Q8_0.gguf","lfs":{"oid":"2222222222222222222222222222222222222222222222222222222222222222","size":3285473440,"pointerSize":135}},
            {"type":"file","oid":"d","size":135,"path":"mmproj-Qwen2.5-VL-3B-Instruct-Q8_0.gguf","lfs":{"oid":"3333333333333333333333333333333333333333333333333333333333333333","size":845000000,"pointerSize":135}},
            {"type":"file","oid":"e","size":135,"path":"mmproj-Qwen2.5-VL-3B-Instruct-f16.gguf","lfs":{"oid":"4444444444444444444444444444444444444444444444444444444444444444","size":1338000000,"pointerSize":135}},
            {"type":"directory","oid":"f","size":0,"path":"BF16"},
            {"type":"file","oid":"g","size":135,"path":"BF16/Qwen2.5-VL-3B-Instruct-BF16-00001-of-00002.gguf","lfs":{"oid":"5555555555555555555555555555555555555555555555555555555555555555","size":4000000000,"pointerSize":135}},
            {"type":"file","oid":"h","size":135,"path":"BF16/Qwen2.5-VL-3B-Instruct-BF16-00002-of-00002.gguf","lfs":{"oid":"6666666666666666666666666666666666666666666666666666666666666666","size":2000000000,"pointerSize":135}}
        ]"#,
        )
        .unwrap()
    }

    #[test]
    fn groups_variants_and_mmproj() {
        let r = group_files("ggml-org/Qwen2.5-VL-3B-Instruct-GGUF", tree());
        assert_eq!(r.variants.len(), 3);
        assert_eq!(r.variants[0].quant, "Q4_K_M");
        let bf16 = r.variants.iter().find(|v| v.quant == "BF16").unwrap();
        assert_eq!(bf16.parts.len(), 2);
        assert_eq!(bf16.size, 6_000_000_000);
        assert!(bf16.parts[0].path.contains("00001"));
        assert!(r.is_vision());
        assert!(r.best_mmproj().unwrap().path.contains("f16"));
        assert_eq!(r.params_b, Some(3.0));
    }

    #[test]
    fn recommends_fitting_variant() {
        let r = group_files("ggml-org/Qwen2.5-VL-3B-Instruct-GGUF", tree());
        let hw = crate::hardware::Hardware {
            ram_total: 8 << 30,
            ram_available: 4 << 30,
            gpus: vec![],
            threads: 8,
            unified_memory: false,
        };
        assert_eq!(recommend(&r, &hw).unwrap().quant, "Q4_K_M");
        let big = crate::hardware::Hardware {
            ram_total: 64 << 30,
            ram_available: 40 << 30,
            gpus: vec![crate::hardware::Gpu { name: "x".into(), vram: 24 << 30 }],
            threads: 16,
            unified_memory: false,
        };
        assert_eq!(recommend(&r, &big).unwrap().quant, "Q8_0");
    }

    #[test]
    fn parses_refs() {
        assert_eq!(parse_repo_ref("https://huggingface.co/Qwen/Qwen3-8B-GGUF/tree/main"), Some(("Qwen/Qwen3-8B-GGUF".into(), None)));
        assert_eq!(parse_repo_ref("ggml-org/gemma-3-4b-it-GGUF:q4_k_m"), Some(("ggml-org/gemma-3-4b-it-GGUF".into(), Some("Q4_K_M".into()))));
        assert_eq!(parse_repo_ref("hello"), None);
        assert_eq!(parse_repo_ref("a b/c"), None);
    }

    #[test]
    fn search_hit_parses_gated_strings() {
        let hits: Vec<SearchHit> = serde_json::from_str(
            r#"[{"_id":"x","id":"meta-llama/Llama-3.2-3B-Instruct","downloads":5,"likes":2,"tags":["gguf"],"gated":"manual"},
                {"id":"Qwen/Qwen3-4B-GGUF","gated":false}]"#,
        )
        .unwrap();
        assert!(hits[0].gated && hits[0].has_gguf());
        assert!(!hits[1].gated);
    }

    #[test]
    fn url_encodes_paths() {
        assert_eq!(
            resolve_url("a/b", "BF16/x y.gguf"),
            "https://huggingface.co/a/b/resolve/main/BF16/x%20y.gguf?download=true"
        );
        assert_eq!(next_link("<https://huggingface.co/api/x?cursor=2>; rel=\"next\"").as_deref(), Some("https://huggingface.co/api/x?cursor=2"));
    }
}
