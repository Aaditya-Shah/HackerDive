//! Renders the Models page with made-up data to PNG files, so the layout can be checked
//! without a window: `hd-ui-preview <out-dir>`.

use buadive_core::LocalConfig;
use hackerdive_local::engine::EngineState;
use hackerdive_local::hardware::{Gpu, Hardware};
use hackerdive_local::hf::{RemoteFile, RepoFiles, SearchHit, Variant};
use hackerdive_local::library::{DownloadJob, InstalledModel, JobState};
use hackerdive_ui::{models_page, HubView, ModelsHost, ModelsUi};
use rune::{col, Cx, El, TextEdit};
use std::path::PathBuf;

struct Demo {
    ui: ModelsUi,
    hv: HubView,
    local: LocalConfig,
    active: Option<String>,
}

impl ModelsHost for Demo {
    fn ui(&self) -> &ModelsUi { &self.ui }
    fn ui_mut(&mut self) -> &mut ModelsUi { &mut self.ui }
    fn hub_view(&self) -> HubView { self.hv.clone() }
    fn local(&self) -> &LocalConfig { &self.local }
    fn local_mut(&mut self) -> &mut LocalConfig { &mut self.local }
    fn save_local(&mut self) {}
    fn active_local_model(&self) -> Option<String> { self.active.clone() }
    fn use_model(&mut self, key: &str) { self.active = Some(key.to_string()); }
    fn run_search(&mut self) {}
    fn open_repo(&mut self, repo: String) { self.ui.open_repo = Some(repo); }
    fn download(&mut self, _repo: String, _quant: String) {}
    fn cancel_download(&mut self, _key: String) {}
    fn clear_downloads(&mut self) {}
    fn delete_model(&mut self, _key: String) {}
    fn load_model(&mut self) {}
    fn unload_model(&mut self) {}
    fn import_model(&mut self) {}
    fn voice_rows(&self) -> Vec<hackerdive_ui::VoiceRow> {
        let r = |t: &str, l: &str, q: &str, mb, inst, act| hackerdive_ui::VoiceRow {
            title: t.into(), langs: l.into(), quant: q.into(), size_mb: mb, installed: inst, active: act, selected: act,
        };
        vec![
            r("Cohere Transcribe 2 Nano", "Cohere 2 (14 lang)", "Q4_K_M", 412, true, true),
            r("Moonshine Medium", "Moonshine (EN)", "Q8_0", 282, true, false),
            r("GigaAM", "GigaAM (RU)", "Q8_0", 238, false, false),
            r("Qwen3 ASR", "Qwen3 (30 lang)", "Q4_K_M", 620, false, false),
        ]
    }
    fn voice_busy(&self) -> Option<u8> { None }
    fn voice_use(&mut self, _: usize) {}
    fn voice_download(&mut self, _: usize) {}
    fn voice_delete(&mut self, _: usize) {}
    fn talk_back(&self) -> bool { true }
    fn set_talk_back(&mut self, _: bool) {}
    fn skills(&self) -> Vec<hackerdive_ui::SkillRow> {
        vec![
            hackerdive_ui::SkillRow { name: "Blender".into(), keywords: "blender, 3d model, render, mesh".into(), source: "learned with Gemini on 2026-12-29".into(), words: 362, path: "a".into() },
            hackerdive_ui::SkillRow { name: "YouTube Studio".into(), keywords: "youtube studio, channel, upload".into(), source: String::new(), words: 140, path: "b".into() },
        ]
    }
    fn skill_learn(&mut self) {}
    fn skill_new(&mut self) {}
    fn skill_edit(&mut self, _: String) {}
    fn skill_delete(&mut self, _: String) {}
    fn skills_folder(&mut self) {}
    fn teaching(&self) -> bool { false }
    fn teach_start(&mut self) {}
    fn teach_stop(&mut self) {}
    fn train_state(&self) -> hackerdive_ui::TrainState {
        hackerdive_ui::TrainState { examples: 24, tools_ready: Some(true), running: false, log: "[14:02:11] epoch 3/3: loss 0.4120\n[14:02:40] DONE MyDive-Q4_K_M.gguf".into(), last_model: Some("MyDive-Q4_K_M.gguf".into()) }
    }
    fn train_install_tools(&mut self) {}
    fn train_local(&mut self) {}
    fn train_online(&mut self) {}
    fn train_share(&mut self) {}
}

const GB: u64 = 1 << 30;
const MB: u64 = 1 << 20;

fn model(repo: &str, quant: &str, size: u64, vision: bool, params: f32) -> InstalledModel {
    InstalledModel {
        key: format!("{repo}:{quant}"),
        repo: repo.into(),
        quant: quant.into(),
        name: repo.rsplit('/').next().unwrap().into(),
        dir: PathBuf::from(r"C:\Users\demo\AppData\Local\HackerDive\models"),
        files: vec!["model.gguf".into()],
        mmproj: vision.then(|| "mmproj.gguf".into()),
        size,
        params_b: Some(params),
        added_unix: 0,
        external: false,
    }
}

fn file(path: &str, size: u64) -> RemoteFile {
    RemoteFile { path: path.into(), size, sha256: None }
}

fn demo() -> Demo {
    // Made-up computer, not a real device.
    let hardware = Hardware {
        ram_total: 32 * GB,
        ram_available: 19 * GB,
        gpus: vec![Gpu { name: "Demo GPU".into(), vram: 8 * GB }],
        threads: 16,
        unified_memory: false,
    };
    let installed = vec![
        model("ggml-org/Qwen3-VL-8B-Instruct-GGUF", "Q4_K_M", 5 * GB + 300 * MB, true, 8.0),
        model("ggml-org/gemma-3-4b-it-GGUF", "Q4_K_M", 3 * GB + 100 * MB, true, 4.0),
        model("Qwen/Qwen3-4B-GGUF", "Q8_0", 4 * GB + 200 * MB, false, 4.0),
    ];
    let jobs = vec![DownloadJob {
        key: "ggml-org/gemma-3-12b-it-GGUF:Q4_K_M".into(),
        repo: "ggml-org/gemma-3-12b-it-GGUF".into(),
        quant: "Q4_K_M".into(),
        state: JobState::Downloading,
        done_bytes: 4 * GB + 600 * MB,
        total_bytes: 8 * GB + 100 * MB,
        speed: 38 * MB,
        current_file: "gemma-3-12b-it-Q4_K_M.gguf".into(),
    }];
    Demo {
        ui: ModelsUi::default(),
        hv: HubView {
            hardware,
            installed,
            jobs,
            engine: EngineState::Ready { model: "ggml-org/Qwen3-VL-8B-Instruct-GGUF:Q4_K_M".into(), port: 1 },
            engine_present: true,
            models_dir: r"C:\Users\demo\AppData\Local\HackerDive\models".into(),
            disk_used: 12 * GB + 600 * MB,
        },
        local: LocalConfig { fallback: vec![buadive_core::ProviderKind::GeminiByok, buadive_core::ProviderKind::Codex], ..LocalConfig::default() },
        active: Some("ggml-org/Qwen3-VL-8B-Instruct-GGUF:Q4_K_M".into()),
    }
}

fn view(s: &Demo, _cx: &mut Cx<Demo>) -> El {
    let k = hackerdive_ui::theme::kit();
    col().w_full().h_full().fill(hackerdive_ui::theme::bg_void()).child(models_page(s, &k))
}

fn main() -> anyhow::Result<()> {
    let out = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    std::fs::create_dir_all(&out)?;
    let size = (1180.0, 1500.0);

    hackerdive_ui::render::render_png(demo(), view, (1180.0, 3400.0), 1.0, &format!("{out}/models-home.png"))?;

    let mut repo = demo();
    repo.hv.jobs.clear();
    repo.ui.open_repo = Some("ggml-org/Qwen2.5-VL-7B-Instruct-GGUF".into());
    repo.ui.repo_files = Some(RepoFiles {
        repo: "ggml-org/Qwen2.5-VL-7B-Instruct-GGUF".into(),
        variants: vec![
            Variant { quant: "Q4_K_M".into(), name: "Qwen2.5-VL-7B-Instruct-Q4_K_M".into(), parts: vec![file("Qwen2.5-VL-7B-Instruct-Q4_K_M.gguf", 4680 * MB)], size: 4680 * MB },
            Variant { quant: "Q8_0".into(), name: "Qwen2.5-VL-7B-Instruct-Q8_0".into(), parts: vec![file("Qwen2.5-VL-7B-Instruct-Q8_0.gguf", 8100 * MB)], size: 8100 * MB },
            Variant {
                quant: "F16".into(),
                name: "Qwen2.5-VL-7B-Instruct-f16".into(),
                parts: vec![file("a-00001-of-00002.gguf", 8 * GB), file("a-00002-of-00002.gguf", 7 * GB + 200 * MB)],
                size: 15 * GB + 200 * MB,
            },
        ],
        mmprojs: vec![file("mmproj-Qwen2.5-VL-7B-Instruct-f16.gguf", 1354 * MB)],
        other_weights: 0,
        params_b: Some(7.0),
    });
    hackerdive_ui::render::render_png(repo, view, size, 1.0, &format!("{out}/models-repo.png"))?;

    let mut search = demo();
    search.hv.jobs.clear();
    search.ui.query = TextEdit::new("qwen vl");
    search.ui.results = Some(vec![
        SearchHit { id: "ggml-org/Qwen2.5-VL-7B-Instruct-GGUF".into(), downloads: 412_000, likes: 120, tags: vec!["gguf".into(), "image-text-to-text".into()], pipeline_tag: Some("image-text-to-text".into()), gated: false },
        SearchHit { id: "ggml-org/Qwen3-VL-30B-A3B-Instruct-GGUF".into(), downloads: 98_000, likes: 64, tags: vec!["gguf".into()], pipeline_tag: Some("image-text-to-text".into()), gated: false },
        SearchHit { id: "Qwen/Qwen2.5-VL-72B-Instruct".into(), downloads: 54_000, likes: 520, tags: vec!["safetensors".into()], pipeline_tag: Some("image-text-to-text".into()), gated: false },
        SearchHit { id: "unsloth/Qwen3-VL-2B-Instruct-GGUF".into(), downloads: 31_000, likes: 22, tags: vec!["gguf".into()], pipeline_tag: None, gated: false },
    ]);
    hackerdive_ui::render::render_png(search, view, size, 1.0, &format!("{out}/models-search.png"))?;

    let mut empty = demo();
    empty.hv.installed.clear();
    empty.hv.jobs.clear();
    empty.hv.engine = EngineState::Stopped;
    empty.hv.disk_used = 0;
    empty.hv.hardware.gpus.clear();
    empty.hv.hardware.ram_total = 16 * GB;
    empty.active = Some("auto".into());
    hackerdive_ui::render::render_png(empty, view, size, 1.0, &format!("{out}/models-first-run.png"))?;
    println!("wrote previews to {out}");
    Ok(())
}
