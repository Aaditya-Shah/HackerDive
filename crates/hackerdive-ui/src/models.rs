//! The Models page: pick, download, run and delete open models from Hugging Face.

use crate::theme::*;
use buadive_core::{LocalConfig, ProviderKind};
use hackerdive_local::catalog::{self, Pick};
use hackerdive_local::engine::EngineState;
use hackerdive_local::fit::{self, FitLevel};
use hackerdive_local::gguf_name::quant_note;
use hackerdive_local::hardware::Hardware;
use hackerdive_local::hf::{RepoFiles, SearchHit};
use hackerdive_local::library::{DownloadJob, InstalledModel, JobState};
use hackerdive_local::{fmt_bytes, fmt_eta};
use rune::{col, el, row, text, Color, El, ScrollSpec, TextEdit};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, SegmentedControl, Switch, TextInput};

/// Page state kept by the window.
pub struct ModelsUi {
    pub query: TextEdit,
    pub gguf_only: bool,
    pub searching: bool,
    pub results: Option<Vec<SearchHit>>,
    pub search_error: Option<String>,
    pub open_repo: Option<String>,
    pub repo_loading: bool,
    pub repo_files: Option<RepoFiles>,
    pub repo_error: Option<String>,
    pub import_path: TextEdit,
    pub token_edit: TextEdit,
    pub confirm_delete: Option<String>,
    pub note: Option<(bool, String)>,
    pub skill_topic: TextEdit,
    pub skill_busy: Option<String>,
    pub confirm_skill_delete: Option<String>,
    pub train_name: TextEdit,
}

impl Default for ModelsUi {
    fn default() -> Self {
        Self {
            query: TextEdit::new(""),
            gguf_only: true,
            searching: false,
            results: None,
            search_error: None,
            open_repo: None,
            repo_loading: false,
            repo_files: None,
            repo_error: None,
            import_path: TextEdit::new(""),
            token_edit: TextEdit::new(""),
            confirm_delete: None,
            note: None,
            skill_topic: TextEdit::new(""),
            skill_busy: None,
            confirm_skill_delete: None,
            train_name: TextEdit::new("MyDive"),
        }
    }
}

/// What the page shows about this computer, its models and the engine.
#[derive(Clone)]
pub struct HubView {
    pub hardware: Hardware,
    pub installed: Vec<InstalledModel>,
    pub jobs: Vec<DownloadJob>,
    pub engine: EngineState,
    pub engine_present: bool,
    pub models_dir: String,
    pub disk_used: u64,
}

impl HubView {
    pub fn live() -> Self {
        let hub = hackerdive_local::hub();
        Self {
            hardware: hub.hardware(),
            installed: hub.installed(),
            jobs: hub.jobs(),
            engine: hub.engine.state(),
            engine_present: hackerdive_local::engine::engine_path().is_some(),
            models_dir: hub.library.root().display().to_string(),
            disk_used: hub.library.total_size(),
        }
    }
}

/// The window that hosts the page supplies state and does the work.
pub trait ModelsHost: 'static {
    fn ui(&self) -> &ModelsUi;
    fn ui_mut(&mut self) -> &mut ModelsUi;
    fn hub_view(&self) -> HubView;
    fn local(&self) -> &LocalConfig;
    fn local_mut(&mut self) -> &mut LocalConfig;
    /// Saves settings after `local_mut` changes.
    fn save_local(&mut self);
    /// The built-in model in use, if the built-in provider is selected.
    fn active_local_model(&self) -> Option<String>;
    fn use_model(&mut self, key: &str);
    fn run_search(&mut self);
    fn open_repo(&mut self, repo: String);
    fn download(&mut self, repo: String, quant: String);
    fn cancel_download(&mut self, key: String);
    fn clear_downloads(&mut self);
    fn delete_model(&mut self, key: String);
    fn load_model(&mut self);
    fn unload_model(&mut self);
    fn import_model(&mut self);
    /// Speech-to-text models, in the same order as the voice crate's list.
    fn voice_rows(&self) -> Vec<VoiceRow>;
    /// Download progress of a voice model, if one is downloading.
    fn voice_busy(&self) -> Option<u8>;
    fn voice_use(&mut self, idx: usize);
    fn voice_download(&mut self, idx: usize);
    fn voice_delete(&mut self, idx: usize);
    /// Speak a short summary when a task ends.
    fn talk_back(&self) -> bool;
    fn set_talk_back(&mut self, on: bool);
    /// Saved skills (how-to notes for apps and sites).
    fn skills(&self) -> Vec<SkillRow>;
    /// Ask a cloud helper to learn the app named in `ui.skill_topic`.
    fn skill_learn(&mut self);
    /// Make an empty skill named in `ui.skill_topic` and open it for editing.
    fn skill_new(&mut self);
    fn skill_edit(&mut self, path: String);
    fn skill_delete(&mut self, path: String);
    fn skills_folder(&mut self);
    /// Teach mode: record the user's own clicks and keys as a skill.
    fn teaching(&self) -> bool;
    fn teach_start(&mut self);
    fn teach_stop(&mut self);
    /// Train my model.
    fn train_state(&self) -> TrainState;
    fn train_install_tools(&mut self);
    fn train_local(&mut self);
    fn train_online(&mut self);
    fn train_share(&mut self);
}

#[derive(Debug, Clone, Default)]
pub struct TrainState {
    pub examples: usize,
    /// None until checked; Some(false) when Python or its packages are missing.
    pub tools_ready: Option<bool>,
    pub running: bool,
    /// Last lines of the trainer's output.
    pub log: String,
    /// The most recent model this PC trained.
    pub last_model: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SkillRow {
    pub name: String,
    pub keywords: String,
    pub source: String,
    pub words: usize,
    pub path: String,
}

#[derive(Debug, Clone, Default)]
pub struct VoiceRow {
    pub title: String,
    pub langs: String,
    pub quant: String,
    pub size_mb: u64,
    pub installed: bool,
    pub active: bool,
    pub selected: bool,
}

pub fn page<S: ModelsHost>(s: &S, k: &Kit) -> El {
    let hv = s.hub_view();
    let ui = s.ui();
    let mut body = col().w_full().max_w(990.0).gap(14.0).px(24.0).py(20.0);
    body = body.child(header(&hv));
    if let Some((ok, msg)) = &ui.note {
        body = body.child(note(*ok, msg));
    }
    if !hv.engine_present {
        body = body.child(note(false, "The built-in engine wasn't found next to the app. Reinstall Hacker Dive to run models on this PC."));
    }
    body = body.child(active_card(s, &hv, k));
    let active_jobs: Vec<&DownloadJob> = hv.jobs.iter().collect();
    if !active_jobs.is_empty() {
        body = body.child(downloads_card(s, &active_jobs, k));
    }
    body = body.child(installed_card(s, &hv, k));
    body = body.child(discover_card(s, &hv, k));
    body = body.child(skills_card(s, k));
    body = body.child(train_card(s, k));
    body = body.child(voice_card(s, k));
    body = body.child(helpers_card(s, k));
    body = body.child(settings_card(s, k));
    col()
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .items_center()
        .child(body)
        .scroll(ScrollSpec::default())
}

fn header(hv: &HubView) -> El {
    row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(16.0)
        .child(
            col()
                .gap(3.0)
                .shrink()
                .min_w(0.0)
                .child(text("Models").font(inter(19.0, 650.0).lh(24.0)).color(text_primary()))
                .child(
                    text("Run open AI models on this computer. No account, no API key, no internet once downloaded.")
                        .font(inter(12.5, 400.0).lh(17.0))
                        .color(text_muted())
                        .wrap(),
                ),
        )
        .child(
            row()
                .px(10.0)
                .py(6.0)
                .gap(7.0)
                .radius(8.0)
                .items_center()
                .fill(bg_elevated())
                .border(1.0, border_subtle())
                .child(dot(if hv.hardware.best_vram() > 0 { accent() } else { info() }))
                .child(small(hv.hardware.summary(), text_muted()).truncate().max_w(380.0)),
        )
}

fn note(ok: bool, msg: &str) -> El {
    let c = if ok { accent() } else { warn() };
    row()
        .w_full()
        .px(12.0)
        .py(9.0)
        .gap(8.0)
        .radius(9.0)
        .items_center()
        .fill(c.alpha(0.08))
        .border(1.0, c.alpha(0.3))
        .child(dot(c))
        .child(small(msg.to_string(), text_primary()).wrap().grow(1.0).shrink().min_w(0.0))
}

fn engine_badge(state: &EngineState) -> El {
    match state {
        EngineState::Stopped => pill("Idle", text_dim()),
        EngineState::Starting { .. } => pill("Loading", warn()),
        EngineState::Ready { .. } => pill("Ready", accent()),
        EngineState::Failed { .. } => pill("Error", danger()),
    }
}

fn active_card<S: ModelsHost>(s: &S, hv: &HubView, k: &Kit) -> El {
    let active = s.active_local_model();
    let using_builtin = active.is_some();
    let key = active.clone().unwrap_or_default();
    let model = if key.is_empty() || key == "auto" { hv.installed.first() } else { hv.installed.iter().find(|m| m.key == key) };
    let mut content = col().w_full().gap(12.0);
    let title_line = match model {
        Some(m) => format!("{}  ·  {}", m.display(), fmt_bytes(m.size)),
        None if hv.installed.is_empty() => "No model downloaded yet".to_string(),
        None => "Pick a model below".to_string(),
    };
    let detail = match (model, &hv.engine) {
        (_, EngineState::Failed { message, .. }) => message.clone(),
        (Some(m), EngineState::Ready { .. }) => format!(
            "Loaded and answering on this PC. {}",
            if m.vision() { "It can see screenshots." } else { "Text only: it reads the app's control list." }
        ),
        (Some(_), EngineState::Starting { .. }) => "Loading into memory. Big models take a minute the first time.".into(),
        (Some(m), _) => format!(
            "Loads automatically when you start a task. {}",
            if m.vision() { "It can see screenshots." } else { "Text only: it reads the app's control list." }
        ),
        (None, _) => "Download one below. Hacker Dive suggests a size that fits this computer.".into(),
    };
    content = content.child(
        row()
            .w_full()
            .items_center()
            .gap(12.0)
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(3.0)
                    .child(
                        row()
                            .gap(8.0)
                            .items_center()
                            .child(text(title_line).font(inter(14.0, 600.0).lh(18.0)).color(text_primary()).truncate())
                            .child(engine_badge(&hv.engine)),
                    )
                    .child(small(detail, text_dim()).wrap()),
            )
            .child(match (&hv.engine, model.is_some()) {
                (EngineState::Ready { .. }, _) | (EngineState::Starting { .. }, _) => Button::new("Unload")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Regular)
                    .on_press(|s: &mut S| s.unload_model())
                    .build(k)
                    .key("hd-unload"),
                (_, true) => Button::new("Load now")
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Regular)
                    .on_press(|s: &mut S| s.load_model())
                    .build(k)
                    .key("hd-load"),
                _ => el(),
            }),
    );
    content = content.child(
        row()
            .w_full()
            .py(2.0)
            .items_center()
            .justify_between()
            .gap(12.0)
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text("Use the built-in model for tasks").font(inter(13.0, 500.0).lh(16.0)).color(text_primary()))
                    .child(small("Off means your selected provider in Settings answers instead.", text_dim())),
            )
            .child(
                Switch::new(using_builtin)
                    .key("hd-use-builtin")
                    .label("Use the built-in model for tasks")
                    .hide_label()
                    .track_on_color(accent())
                    .on_toggle(|s: &mut S| {
                        if s.active_local_model().is_some() {
                            s.use_model("");
                        } else {
                            s.use_model("auto");
                        }
                    })
                    .build(k),
            ),
    );
    content = content.child(toggle(
        "Thinking",
        "On: the model reasons, plans big goals into steps and learns new apps first. Off: ultra fast, it answers and acts straight away with no thinking, planning or lookups. Saved skills still apply.",
        !s.local().no_thinking,
        "hd-thinking",
        |s: &mut S| {
            let v = !s.local().no_thinking;
            s.local_mut().no_thinking = v;
            s.save_local();
        },
        k,
    ));
    content = content.child(toggle(
        "Live screen watching",
        "Watches the active window several times a second while a task runs, so each step waits for the screen to finish changing and knows what moved. Frames stay in memory and are never saved.",
        s.local().live_watch,
        "hd-live-watch",
        |s: &mut S| {
            let v = !s.local().live_watch;
            s.local_mut().live_watch = v;
            s.save_local();
        },
        k,
    ));
    let no_model_on = s.local().no_model;
    content = content.child(toggle(
        "Run without a model",
        "Instant built-in commands only: open apps, sites and folders, search Google or YouTube, scroll, tabs, play or pause, type text, press keys, click a button by name. Anything else says it needs a model. This also happens automatically when no model is downloaded.",
        no_model_on,
        "hd-no-model",
        |s: &mut S| {
            let v = !s.local().no_model;
            s.local_mut().no_model = v;
            s.save_local();
        },
        k,
    ));
    card("Active model", None, content)
}

fn downloads_card<S: ModelsHost>(_s: &S, jobs: &[&DownloadJob], k: &Kit) -> El {
    let mut list = col().w_full().gap(10.0);
    let any_finished = jobs.iter().any(|j| !j.active());
    for j in jobs {
        let key = j.key.clone();
        let (status, color) = match &j.state {
            JobState::Queued => ("Waiting…".to_string(), text_dim()),
            JobState::Downloading => (
                format!(
                    "{} of {}{}{}",
                    fmt_bytes(j.done_bytes),
                    fmt_bytes(j.total_bytes),
                    if j.speed > 0 { format!(" · {}/s", fmt_bytes(j.speed)) } else { String::new() },
                    j.eta_secs().map(|e| format!(" · {}", fmt_eta(e))).unwrap_or_default()
                ),
                text_muted(),
            ),
            JobState::Verifying => ("Checking the file's SHA-256 fingerprint…".to_string(), info()),
            JobState::Done => ("Downloaded and checked. Ready to use.".to_string(), accent()),
            JobState::Failed(m) => (m.clone(), danger()),
            JobState::Cancelled => ("Cancelled. Start it again to resume where it stopped.".to_string(), text_dim()),
        };
        let mut r = col()
            .w_full()
            .gap(7.0)
            .px(12.0)
            .py(10.0)
            .radius(9.0)
            .fill(bg_code())
            .border(1.0, border_subtle())
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(10.0)
                    .child(
                        text(format!("{}  ·  {}", short_repo(&j.repo), j.quant))
                            .font(inter(12.5, 600.0).lh(16.0))
                            .color(text_primary())
                            .truncate()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0),
                    )
                    .child(if j.active() {
                        let k2 = key.clone();
                        Button::new("Cancel")
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Small)
                            .on_press(move |s: &mut S| s.cancel_download(k2.clone()))
                            .build(k)
                            .key(format!("hd-cancel-{key}"))
                    } else if matches!(j.state, JobState::Failed(_) | JobState::Cancelled) {
                        let (repo, quant) = (j.repo.clone(), j.quant.clone());
                        Button::new("Retry")
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .on_press(move |s: &mut S| s.download(repo.clone(), quant.clone()))
                            .build(k)
                            .key(format!("hd-retry-{key}"))
                    } else {
                        el()
                    }),
            );
        if j.active() {
            r = r.child(progress(j.fraction(), if matches!(j.state, JobState::Verifying) { info() } else { accent() }));
        }
        r = r.child(small(status, color).wrap());
        list = list.child(r);
    }
    let mut c = col().w_full().gap(10.0).child(list);
    if any_finished {
        c = c.child(
            row().child(
                Button::new("Clear finished")
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut S| s.clear_downloads())
                    .build(k)
                    .key("hd-clear-dl"),
            ),
        );
    }
    card("Downloads", Some("Downloads resume if the connection drops. Every file is checked against Hugging Face's SHA-256 fingerprint."), c)
}

fn installed_card<S: ModelsHost>(s: &S, hv: &HubView, k: &Kit) -> El {
    let active = s.active_local_model();
    let resolved_active = match active.as_deref() {
        Some("auto") | Some("") => hv.installed.first().map(|m| m.key.clone()),
        Some(k) => Some(k.to_string()),
        None => None,
    };
    let mut list = col().w_full().gap(8.0);
    if hv.installed.is_empty() {
        list = list.child(small("Nothing here yet. Pick a model under Get models.", text_dim()));
    }
    for m in &hv.installed {
        let is_active = resolved_active.as_deref() == Some(m.key.as_str());
        let fitness = fit::estimate(&hv.hardware, m.size, 0, m.params_b);
        let key = m.key.clone();
        let confirming = s.ui().confirm_delete.as_deref() == Some(m.key.as_str());
        let mut badges = row().gap(6.0).items_center();
        badges = badges.child(pill(if m.vision() { "Sees screen" } else { "Text only" }, if m.vision() { info() } else { text_muted() }));
        if m.external {
            badges = badges.child(pill("Imported", text_muted()));
        }
        badges = badges.child(small(format!("{} · {}", fmt_bytes(m.size), fitness.label), text_dim()));
        let actions = row()
            .gap(6.0)
            .items_center()
            .child(if is_active {
                pill("In use", accent())
            } else {
                let k2 = key.clone();
                Button::new("Use")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S| s.use_model(&k2))
                    .build(k)
                    .key(format!("hd-use-{key}"))
            })
            .child(if confirming {
                let k2 = key.clone();
                row()
                    .gap(6.0)
                    .child(
                        Button::new(if m.external { "Forget it" } else { "Delete files" })
                            .variant(ButtonVariant::Danger)
                            .control_size(ControlSize::Small)
                            .on_press(move |s: &mut S| s.delete_model(k2.clone()))
                            .build(k)
                            .key(format!("hd-del-yes-{key}")),
                    )
                    .child(
                        Button::new("Keep")
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Small)
                            .on_press(|s: &mut S| s.ui_mut().confirm_delete = None)
                            .build(k)
                            .key(format!("hd-del-no-{key}")),
                    )
            } else {
                let k2 = key.clone();
                Button::new("Delete")
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S| s.ui_mut().confirm_delete = Some(k2.clone()))
                    .build(k)
                    .key(format!("hd-del-{key}"))
            });
        list = list.child(
            row()
                .w_full()
                .px(12.0)
                .py(10.0)
                .gap(12.0)
                .radius(9.0)
                .items_center()
                .fill(if is_active { accent().alpha(0.06) } else { bg_code() })
                .border(1.0, if is_active { accent().alpha(0.4) } else { border_subtle() })
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(5.0)
                        .child(text(m.display()).font(inter(13.0, 600.0).lh(16.0)).color(text_primary()).truncate())
                        .child(badges),
                )
                .child(actions),
        );
    }
    let sub = format!(
        "{} on disk in {}",
        fmt_bytes(hv.disk_used),
        hv.models_dir
    );
    let mut c = col().w_full().gap(12.0).child(list);
    c = c.child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                TextInput::new(&s.ui().import_path)
                    .width(None)
                    .placeholder("Already have a .gguf? Paste its full path to add it without copying")
                    .on_edit(|s: &mut S| &mut s.ui_mut().import_path)
                    .on_submit(|s: &mut S, _| s.import_model())
                    .build(k)
                    .label("Import a GGUF file")
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0),
            )
            .child(
                Button::new("Add file")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Regular)
                    .on_press(|s: &mut S| s.import_model())
                    .build(k)
                    .key("hd-import"),
            ),
    );
    card("On this PC", Some(&sub), c)
}

fn short_repo(repo: &str) -> String {
    repo.to_string()
}

fn fit_color(level: FitLevel) -> Color {
    match level {
        FitLevel::Gpu => accent(),
        FitLevel::Mixed => accent(),
        FitLevel::Cpu => info(),
        FitLevel::Tight => warn(),
        FitLevel::TooBig => danger(),
    }
}

/// Quick guess for a repo before its files are listed: a Q4_K_M build is about 0.6 GB per billion parameters.
fn rough_fit(hw: &Hardware, params_b: Option<f32>, vision: bool) -> Option<fit::FitEstimate> {
    let p = params_b?;
    let weights = (p as f64 * 0.6 * 1024.0 * 1024.0 * 1024.0) as u64;
    let mm = if vision { 700u64 << 20 } else { 0 };
    Some(fit::estimate(hw, weights, mm, Some(p)))
}

fn discover_card<S: ModelsHost>(s: &S, hv: &HubView, k: &Kit) -> El {
    let ui = s.ui();
    let mut c = col().w_full().gap(12.0);
    c = c.child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                TextInput::new(&ui.query)
                    .width(None)
                    .placeholder("Search Hugging Face, e.g. qwen vl, gemma, llama 3, or paste a model link")
                    .on_edit(|s: &mut S| &mut s.ui_mut().query)
                    .on_submit(|s: &mut S, _| s.run_search())
                    .build(k)
                    .label("Search models")
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0),
            )
            .child(
                Button::new(if ui.searching { "Searching…" } else { "Search" })
                    .disabled(ui.searching)
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Regular)
                    .on_press(|s: &mut S| s.run_search())
                    .build(k)
                    .key("hd-search"),
            ),
    );
    c = c.child(
        row()
            .gap(10.0)
            .items_center()
            .child(
                Switch::new(ui.gguf_only)
                    .key("hd-gguf-only")
                    .label("Ready-to-run (GGUF) only")
                    .hide_label()
                    .track_on_color(accent())
                    .on_toggle(|s: &mut S| {
                        let v = !s.ui().gguf_only;
                        s.ui_mut().gguf_only = v;
                        if s.ui().results.is_some() {
                            s.run_search();
                        }
                    })
                    .build(k),
            )
            .child(small("Ready-to-run (GGUF) only", text_muted()))
            .child(small("· Hacker Dive runs GGUF files. Other formats show a link to a GGUF version.", text_dim())),
    );
    if let Some(err) = &ui.search_error {
        c = c.child(small(err.clone(), danger()).wrap());
    }

    // Detail panel for the opened repo comes first, so clicking a result shows it right under the search.
    if let Some(repo) = ui.open_repo.clone() {
        c = c.child(repo_panel(s, hv, &repo, k));
    }

    match &ui.results {
        Some(hits) => {
            c = c.child(
                row()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(label(&format!("{} results, most downloaded first", hits.len())))
                    .child(
                        Button::new("Show suggestions")
                            .variant(ButtonVariant::GhostMuted)
                            .control_size(ControlSize::Small)
                            .on_press(|s: &mut S| {
                                s.ui_mut().results = None;
                                s.ui_mut().search_error = None;
                            })
                            .build(k)
                            .key("hd-show-picks"),
                    ),
            );
            let mut list = col().w_full().gap(6.0);
            for h in hits.iter().take(40) {
                list = list.child(hit_row(s, hv, h, k));
            }
            if hits.is_empty() {
                list = list.child(small("No models matched. Try fewer words, or turn off Ready-to-run only.", text_dim()));
            }
            c = c.child(list);
        }
        None => {
            c = c.child(
                row()
                    .gap(8.0)
                    .items_center()
                    .child(label("Screen agents"))
                    .child(small("2B models trained only to click, type, drag and scroll. One click opens them.", text_dim())),
            );
            let mut agents = row().w_full().flex_wrap().gap(8.0);
            for p in catalog::SCREEN_AGENTS {
                agents = agents.child(pick_tile(s, hv, p, false));
            }
            c = c.child(agents);
            c = c.child(label("Suggested for computer control"));
            let starter = catalog::starter_for(&hv.hardware);
            let mut grid = row().w_full().flex_wrap().gap(8.0);
            for p in catalog::PICKS {
                grid = grid.child(pick_tile(s, hv, p, p.repo == starter.repo));
            }
            c = c.child(grid);
        }
    }
    card(
        "Get models",
        Some("Any GGUF model on Hugging Face works, from tiny 0.5B models to 70B+. Hacker Dive shows the size and whether it fits before you download."),
        c,
    )
}

fn pick_tile<S: ModelsHost>(s: &S, hv: &HubView, p: &'static Pick, starter: bool) -> El {
    let est = rough_fit(&hv.hardware, Some(p.params_b), p.vision);
    let opened = s.ui().open_repo.as_deref() == Some(p.repo);
    let repo = p.repo.to_string();
    let mut tile = col()
        .key(format!("hd-pick-{}", p.repo))
        .w(290.0)
        .px(12.0)
        .py(11.0)
        .gap(6.0)
        .radius(10.0)
        .fill(if opened { bg_hover() } else { bg_code() })
        .border(1.0, if starter { accent().alpha(0.55) } else if opened { border_strong() } else { border_subtle() })
        .hover(bg_hover())
        .on_press(move |s: &mut S| s.open_repo(repo.clone()))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(text(p.title).font(inter(13.0, 600.0).lh(16.0)).color(text_primary()).truncate().grow(1.0).shrink().min_w(0.0))
                .child(if starter { pill("Best start", accent()) } else { el() }),
        )
        .child(small(p.blurb, text_dim()).wrap());
    let mut meta = row().gap(6.0).items_center().flex_wrap();
    if catalog::SCREEN_AGENTS.iter().any(|a| a.repo == p.repo) {
        meta = meta.child(pill("Screen agent", accent()));
    }
    meta = meta.child(pill(if p.vision { "Sees screen" } else { "Text only" }, if p.vision { info() } else { text_muted() }));
    if let Some(e) = est {
        meta = meta.child(small(format!("~{} · {}", fmt_bytes(e.needed), e.label), fit_color(e.level)));
    }
    tile = tile.child(meta);
    tile
}

fn hit_row<S: ModelsHost>(s: &S, hv: &HubView, h: &SearchHit, _k: &Kit) -> El {
    let repo = h.id.clone();
    let opened = s.ui().open_repo.as_deref() == Some(h.id.as_str());
    let est = rough_fit(&hv.hardware, h.params_b(), h.looks_vision());
    let mut meta = row().gap(6.0).items_center().flex_wrap();
    if h.looks_vision() {
        meta = meta.child(pill("Vision", info()));
    }
    if !h.has_gguf() {
        meta = meta.child(pill("Not GGUF", warn()));
    }
    if h.gated {
        meta = meta.child(pill("Needs token", warn()));
    }
    meta = meta.child(small(format!("{} downloads · {} likes", compact(h.downloads), compact(h.likes)), text_dim()));
    if let Some(e) = est {
        meta = meta.child(small(format!("· {}", e.label), fit_color(e.level)));
    }
    row()
        .key(format!("hd-hit-{}", h.id))
        .w_full()
        .px(12.0)
        .py(9.0)
        .gap(10.0)
        .radius(9.0)
        .items_center()
        .fill(if opened { bg_hover() } else { bg_code() })
        .border(1.0, if opened { border_strong() } else { border_subtle() })
        .hover(bg_hover())
        .on_press(move |s: &mut S| s.open_repo(repo.clone()))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(4.0)
                .child(text(h.id.clone()).font(inter(12.5, 600.0).lh(16.0)).color(text_primary()).truncate())
                .child(meta),
        )
        .child(small(if opened { "Open" } else { "View files ›" }, text_muted()))
}

fn compact(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}K", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

fn repo_panel<S: ModelsHost>(s: &S, hv: &HubView, repo: &str, k: &Kit) -> El {
    let ui = s.ui();
    let mut panel = col()
        .w_full()
        .px(14.0)
        .py(13.0)
        .gap(10.0)
        .radius(11.0)
        .fill(bg_elevated())
        .border(1.0, border_strong())
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(text(repo.to_string()).font(inter(13.5, 650.0).lh(17.0)).color(text_primary()).truncate().shrink().min_w(0.0))
                .child(
                    Button::new("Close")
                        .variant(ButtonVariant::GhostMuted)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut S| {
                            let u = s.ui_mut();
                            u.open_repo = None;
                            u.repo_files = None;
                            u.repo_error = None;
                        })
                        .build(k)
                        .key("hd-repo-close"),
                ),
        );
    if ui.repo_loading {
        return panel.child(small("Reading the file list from Hugging Face…", text_muted()));
    }
    if let Some(err) = &ui.repo_error {
        return panel.child(small(err.clone(), danger()).wrap());
    }
    let Some(files) = ui.repo_files.as_ref().filter(|f| f.repo == repo) else {
        return panel;
    };
    if files.variants.is_empty() {
        let name = repo.rsplit('/').next().unwrap_or(repo).to_string();
        let q = format!("{name} GGUF");
        return panel
            .child(
                small(
                    if files.other_weights > 0 {
                        "This repo has the original weights (safetensors), not GGUF files, so it can't run directly. Community members usually publish GGUF versions."
                    } else {
                        "This repo has no GGUF model files."
                    },
                    text_muted(),
                )
                .wrap(),
            )
            .child(
                row().child(
                    Button::new("Find GGUF versions")
                        .variant(ButtonVariant::Contrast)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| {
                            s.ui_mut().query = TextEdit::new(&q);
                            s.ui_mut().gguf_only = true;
                            s.run_search();
                        })
                        .build(k)
                        .key("hd-find-gguf"),
                ),
            );
    }
    let mm_size = files.best_mmproj().map(|m| m.size).unwrap_or(0);
    let recommended = hackerdive_local::hf::recommend(files, &hv.hardware).map(|v| v.quant.clone());
    let show_too_big = s.local().show_too_big;
    panel = panel.child(
        small(
            match files.best_mmproj() {
                Some(m) => format!(
                    "Sees screenshots: the {} vision file ({}) downloads with any build.",
                    m.path.rsplit('/').next().unwrap_or(&m.path),
                    fmt_bytes(m.size)
                ),
                None => "Text only: no vision file in this repo. It works from the app's control list.".to_string(),
            },
            text_muted(),
        )
        .wrap(),
    );
    let mut list = col().w_full().gap(5.0);
    let mut hidden = 0;
    for v in &files.variants {
        let est = fit::estimate(&hv.hardware, v.size, mm_size, files.params_b);
        if !est.level.runs() && !show_too_big && recommended.as_deref() != Some(v.quant.as_str()) {
            hidden += 1;
            continue;
        }
        let key = hackerdive_local::library::key_for(repo, &v.quant);
        let installed = hv.installed.iter().any(|m| m.key == key);
        let downloading = hv.jobs.iter().any(|j| j.key == key && j.active());
        let is_rec = recommended.as_deref() == Some(v.quant.as_str());
        let (repo2, quant2) = (repo.to_string(), v.quant.clone());
        let parts = if v.parts.len() > 1 { format!(" · {} parts", v.parts.len()) } else { String::new() };
        list = list.child(
            row()
                .key(format!("hd-var-{key}"))
                .w_full()
                .px(11.0)
                .py(8.0)
                .gap(10.0)
                .radius(8.0)
                .items_center()
                .fill(if is_rec { accent().alpha(0.06) } else { bg_code() })
                .border(1.0, if is_rec { accent().alpha(0.45) } else { border_subtle() })
                .child(text(v.quant.clone()).font(inter(12.5, 650.0).lh(16.0)).color(text_primary()).w(104.0).truncate())
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            row()
                                .gap(6.0)
                                .items_center()
                                .child(small(format!("{}{parts}", fmt_bytes(v.size)), text_primary()))
                                .child(small(format!("· {}", quant_note(&v.quant)), text_dim()))
                                .child(if is_rec { pill("Recommended", accent()) } else { el() }),
                        )
                        .child(small(format!("{} · {}", est.label, est.detail), fit_color(est.level)).truncate()),
                )
                .child(if installed {
                    pill("Downloaded", accent())
                } else if downloading {
                    pill("Downloading", info())
                } else {
                    Button::new(if est.level.runs() { "Download" } else { "Download anyway" })
                        .variant(if is_rec { ButtonVariant::Contrast } else { ButtonVariant::Neutral })
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut S| s.download(repo2.clone(), quant2.clone()))
                        .build(k)
                        .key(format!("hd-dl-{key}"))
                }),
        );
    }
    panel = panel.child(list);
    if hidden > 0 {
        panel = panel.child(
            row()
                .gap(8.0)
                .items_center()
                .child(small(format!("{hidden} larger builds hidden because they won't fit in this PC's memory."), text_dim()))
                .child(
                    Button::new("Show them")
                        .variant(ButtonVariant::GhostMuted)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut S| {
                            s.local_mut().show_too_big = true;
                            s.save_local();
                        })
                        .build(k)
                        .key("hd-show-big"),
                ),
        );
    }
    panel
}

fn settings_card<S: ModelsHost>(s: &S, k: &Kit) -> El {
    let cfg = s.local();
    let gpu_idx = if cfg.gpu_off { 1 } else { 0 };
    let ctx_choices: [u32; 4] = [0, 8192, 16384, 32768];
    let ctx_idx = ctx_choices.iter().position(|c| *c == cfg.context).unwrap_or(0);
    let content = col()
        .w_full()
        .gap(14.0)
        .child(
            row()
                .w_full()
                .gap(20.0)
                .flex_wrap()
                .child(
                    col()
                        .gap(5.0)
                        .child(label("Graphics card"))
                        .child(
                            SegmentedControl::new(&["Use GPU when found", "CPU only"], Some(gpu_idx))
                                .key("hd-seg-gpu")
                                .fit()
                                .on_pick(|s: &mut S, idx: usize, _| {
                                    s.local_mut().gpu_off = idx == 1;
                                    s.save_local();
                                })
                                .build(k),
                        ),
                )
                .child(
                    col()
                        .gap(5.0)
                        .child(label("Context length"))
                        .child(
                            SegmentedControl::new(&["Auto", "8K", "16K", "32K"], Some(ctx_idx))
                                .key("hd-seg-ctx")
                                .fit()
                                .on_pick(move |s: &mut S, idx: usize, _| {
                                    s.local_mut().context = ctx_choices[idx.min(3)];
                                    s.save_local();
                                })
                                .build(k),
                        ),
                ),
        )
        .child(toggle(
            "Always send valid plans",
            "Locks the model's reply to the JSON format Hacker Dive reads, so small models can't break a task. Turn off only for testing.",
            cfg.strict_json,
            "hd-strict",
            |s: &mut S| {
                let v = !s.local().strict_json;
                s.local_mut().strict_json = v;
                s.save_local();
            },
            k,
        ))
        .child(
            col()
                .gap(5.0)
                .child(label("Hugging Face token (optional)"))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(
                            TextInput::new(&s.ui().token_edit)
                                .width(None)
                                .secure()
                                .placeholder(if cfg.hf_token.is_empty() { "Only for gated models such as Llama. Starts with hf_" } else { "Saved. Paste a new one to replace it" })
                                .on_edit(|s: &mut S| &mut s.ui_mut().token_edit)
                                .on_submit(|s: &mut S, _| save_token(s))
                                .build(k)
                                .label("Hugging Face token")
                                .grow(1.0)
                                .shrink()
                                .min_w(0.0),
                        )
                        .child(
                            Button::new("Save token")
                                .variant(ButtonVariant::Neutral)
                                .control_size(ControlSize::Regular)
                                .on_press(|s: &mut S| save_token(s))
                                .build(k)
                                .key("hd-token-save"),
                        ),
                )
                .child(small("Stored only in Hacker Dive's settings file on this PC and sent only to huggingface.co.", text_dim())),
        );
    card("Engine", Some("The built-in engine is llama.cpp, bundled with Hacker Dive. It runs on Vulkan GPUs (NVIDIA, AMD, Intel) or any 64-bit CPU."), content)
}

fn save_token<S: ModelsHost>(s: &mut S) {
    let t = s.ui().token_edit.text.trim().to_string();
    s.local_mut().hf_token = t;
    s.ui_mut().token_edit = TextEdit::new("");
    s.save_local();
    s.ui_mut().note = Some((true, "Hugging Face token saved.".into()));
}

fn toggle<S: ModelsHost>(title: &str, sub: &str, on: bool, key: &'static str, f: impl Fn(&mut S) + 'static, k: &Kit) -> El {
    row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(12.0)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(text(title.to_string()).font(inter(13.0, 500.0).lh(16.0)).color(text_primary()))
                .child(small(sub.to_string(), text_dim()).wrap()),
        )
        .child(Switch::new(on).key(key).label(title).hide_label().track_on_color(accent()).on_toggle(f).build(k))
}

fn voice_card<S: ModelsHost>(s: &S, k: &Kit) -> El {
    let rows = s.voice_rows();
    let busy = s.voice_busy();
    let mut list = col().w_full().gap(6.0);
    for (i, v) in rows.iter().enumerate() {
        let mut actions = row().gap(6.0).items_center();
        if v.active {
            actions = actions.child(pill("In use", accent()));
        } else if v.installed {
            actions = actions.child(
                Button::new("Use")
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Small)
                    .disabled(busy.is_some())
                    .on_press(move |s: &mut S| s.voice_use(i))
                    .build(k)
                    .key(format!("hd-voice-use-{i}")),
            );
        } else if busy.is_some() && v.selected {
            actions = actions.child(small(format!("Downloading {}%", busy.unwrap_or(0)), info()));
        } else {
            actions = actions.child(
                Button::new(format!("Download {} MB", v.size_mb))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .disabled(busy.is_some())
                    .on_press(move |s: &mut S| s.voice_download(i))
                    .build(k)
                    .key(format!("hd-voice-dl-{i}")),
            );
        }
        if v.installed {
            actions = actions.child(
                Button::new("Delete")
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .disabled(busy.is_some())
                    .on_press(move |s: &mut S| s.voice_delete(i))
                    .build(k)
                    .key(format!("hd-voice-del-{i}")),
            );
        }
        list = list.child(
            row()
                .key(format!("hd-voice-{i}"))
                .w_full()
                .px(12.0)
                .py(10.0)
                .gap(10.0)
                .items_center()
                .radius(10.0)
                .fill(bg_code())
                .border(1.0, if v.active { accent().alpha(0.55) } else { border_subtle() })
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(v.title.clone()).font(inter(13.0, 600.0).lh(16.0)).color(text_primary()))
                        .child(small(format!("{} · {} · {} MB", v.langs, v.quant, v.size_mb), text_dim())),
                )
                .child(actions),
        );
    }
    let content = col()
        .w_full()
        .gap(12.0)
        .child(list)
        .child(toggle(
            "Talk back",
            "Hacker Dive says a short summary out loud when it finishes or gets stuck, using Windows' own voice. Hold the voice key to talk to it while it works.",
            s.talk_back(),
            "hd-talk-back",
            |s: &mut S| {
                let v = !s.talk_back();
                s.set_talk_back(v);
            },
            k,
        ));
    card(
        "Voice",
        Some("Speech models turn your voice into commands. They run on this PC; nothing is sent anywhere."),
        content,
    )
}

const HELPER_CHOICES: &[ProviderKind] = &[
    ProviderKind::GeminiByok,
    ProviderKind::OpenAiByok,
    ProviderKind::AnthropicByok,
    ProviderKind::Codex,
    ProviderKind::Antigravity,
    ProviderKind::Claude,
    ProviderKind::Cursor,
    ProviderKind::OpenCode,
    ProviderKind::Grok,
    ProviderKind::Kiro,
    ProviderKind::Pi,
];

fn helpers_card<S: ModelsHost>(s: &S, k: &Kit) -> El {
    let cfg = s.local();
    let mut chips = row().w_full().flex_wrap().gap(6.0);
    for kind in HELPER_CHOICES.iter().cloned() {
        let pos = cfg.fallback.iter().position(|p| *p == kind);
        let key = format!("hd-helper-{}", kind.id());
        let on = pos.is_some();
        let title = match pos {
            Some(n) => format!("{}. {}", n + 1, kind.short_name()),
            None => kind.short_name().to_string(),
        };
        chips = chips.child(
            row()
                .key(key)
                .px(11.0)
                .py(6.0)
                .radius(999.0)
                .fill(if on { accent().alpha(0.16) } else { bg_code() })
                .border(1.0, if on { accent().alpha(0.6) } else { border_subtle() })
                .hover(bg_hover())
                .on_press(move |s: &mut S| {
                    let kind = kind.clone();
                    let list = &mut s.local_mut().fallback;
                    if let Some(i) = list.iter().position(|p| *p == kind) {
                        list.remove(i);
                    } else {
                        list.push(kind);
                    }
                    s.save_local();
                })
                .child(text(title).font(inter(12.5, 500.0).lh(15.0)).color(if on { text_primary() } else { text_muted() })),
        );
    }
    let t_choices: [u32; 3] = [30, 60, 120];
    let t_now = if cfg.fallback_timeout_secs == 0 { 60 } else { cfg.fallback_timeout_secs };
    let t_idx = t_choices.iter().position(|t| *t == t_now).unwrap_or(1);
    let content = col()
        .w_full()
        .gap(12.0)
        .child(small("Tap in the order to try them. Each one must already be signed in or have its API key under Settings > Providers.", text_dim()).wrap())
        .child(chips)
        .child(
            col()
                .gap(5.0)
                .child(label("Move to the next helper after"))
                .child(
                    SegmentedControl::new(&["30 s", "60 s", "2 min"], Some(t_idx))
                        .key("hd-seg-helper-wait")
                        .fit()
                        .on_pick(move |s: &mut S, idx: usize, _| {
                            s.local_mut().fallback_timeout_secs = t_choices[idx.min(2)];
                            s.save_local();
                        })
                        .build(k),
                ),
        )
        .child(small(
            if cfg.fallback.is_empty() {
                "No helpers set. Everything stays on this PC."
            } else {
                "When the built-in model fails, errors, hits a limit or is too slow, the step goes to helper 1, then 2, and so on. Screenshots of the task go to that provider."
            },
            if cfg.fallback.is_empty() { text_dim() } else { warn() },
        ).wrap());
    card(
        "Helpers when the built-in model is stuck",
        Some("Small local models can't do everything. Pick cloud providers to take over hard steps such as Blender, AutoCAD or free drawing."),
        content,
    )
}

fn skills_card<S: ModelsHost>(s: &S, k: &Kit) -> El {
    let ui = s.ui();
    let busy = ui.skill_busy.clone();
    let rows = s.skills();
    let mut c = col().w_full().gap(10.0);
    c = c.child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                TextInput::new(&ui.skill_topic)
                    .width(None)
                    .placeholder("App or website, e.g. Blender, AutoCAD, YouTube Studio, Google Flow")
                    .on_edit(|s: &mut S| &mut s.ui_mut().skill_topic)
                    .on_submit(|s: &mut S, _| s.skill_learn())
                    .build(k)
                    .label("Skill to learn")
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0),
            )
            .child(
                Button::new(if busy.is_some() { "Learning…" } else { "Learn from docs" })
                    .disabled(busy.is_some())
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Regular)
                    .on_press(|s: &mut S| s.skill_learn())
                    .build(k)
                    .key("hd-skill-learn"),
            )
            .child(
                Button::new("Write my own")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Regular)
                    .on_press(|s: &mut S| s.skill_new())
                    .build(k)
                    .key("hd-skill-new"),
            ),
    );
    if let Some(t) = &busy {
        c = c.child(small(format!("Reading {t}'s docs with your helper. This takes up to a couple of minutes."), info()));
    }
    let teaching = s.teaching();
    c = c.child(
        row()
            .w_full()
            .gap(10.0)
            .items_center()
            .px(12.0)
            .py(10.0)
            .radius(10.0)
            .fill(if teaching { danger().alpha(0.12) } else { bg_code() })
            .border(1.0, if teaching { danger().alpha(0.6) } else { border_subtle() })
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text(if teaching { "Recording… do the task now" } else { "Teach by doing" }).font(inter(13.0, 600.0).lh(16.0)).color(text_primary()))
                    .child(small(
                        if teaching {
                            "Every click, shortcut and typed word in other windows is noted. Passwords are never written down. Press Stop when you're done."
                        } else {
                            "Type a name above, press Start, then do the task once yourself. It becomes a skill you can edit and share, and a training example."
                        },
                        text_dim(),
                    ).wrap()),
            )
            .child(
                Button::new(if teaching { "Stop and save" } else { "Start teaching" })
                    .variant(if teaching { ButtonVariant::Danger } else { ButtonVariant::Contrast })
                    .control_size(ControlSize::Regular)
                    .on_press(|s: &mut S| if s.teaching() { s.teach_stop() } else { s.teach_start() })
                    .build(k)
                    .key("hd-teach"),
            ),
    );
    let mut list = col().w_full().gap(6.0);
    for r in rows.iter() {
        let path = r.path.clone();
        let p2 = r.path.clone();
        let p3 = r.path.clone();
        let confirming = ui.confirm_skill_delete.as_deref() == Some(r.path.as_str());
        let mut actions = row().gap(6.0).items_center().child(
            Button::new("Edit")
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S| s.skill_edit(path.clone()))
                .build(k)
                .key(format!("hd-skill-edit-{}", r.path)),
        );
        actions = if confirming {
            actions.child(
                Button::new("Delete for good")
                    .variant(ButtonVariant::Danger)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S| s.skill_delete(p2.clone()))
                    .build(k)
                    .key(format!("hd-skill-del2-{}", r.path)),
            )
        } else {
            actions.child(
                Button::new("Delete")
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S| s.ui_mut().confirm_skill_delete = Some(p3.clone()))
                    .build(k)
                    .key(format!("hd-skill-del-{}", r.path)),
            )
        };
        list = list.child(
            row()
                .w_full()
                .px(12.0)
                .py(10.0)
                .gap(10.0)
                .items_center()
                .radius(10.0)
                .fill(bg_code())
                .border(1.0, border_subtle())
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(r.name.clone()).font(inter(13.0, 600.0).lh(16.0)).color(text_primary()))
                        .child(small(format!("Used when a task says: {}", r.keywords), text_muted()).truncate())
                        .child(small(format!("{} · {} words", if r.source.is_empty() { "written by you" } else { r.source.as_str() }, r.words), text_dim())),
                )
                .child(actions),
        );
    }
    if rows.is_empty() {
        list = list.child(small("No skills yet. Learn one from the docs, or write your own. Hacker Dive also learns an app by itself the first time a task names it, if you've set a helper.", text_dim()).wrap());
    }
    c = c.child(list).child(
        row().gap(8.0).items_center().child(
            Button::new("Open skills folder")
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut S| s.skills_folder())
                .build(k)
                .key("hd-skills-folder"),
        ).child(small("Skills are plain text files on this PC. A skill is added to the model's instructions only when a task names its keywords.", text_dim()).wrap()),
    );
    card(
        "Skills",
        Some("How-to notes for apps like Blender or AutoCAD: menus, shortcuts and scripts. They help small models do tools they weren't trained on."),
        c,
    )
}

fn train_card<S: ModelsHost>(s: &S, k: &Kit) -> El {
    let t = s.train_state();
    let mut c = col().w_full().gap(10.0);
    c = c.child(
        row()
            .gap(14.0)
            .items_center()
            .child(text(format!("{}", t.examples)).font(inter(26.0, 700.0).lh(30.0)).color(if t.examples > 0 { accent() } else { text_muted() }))
            .child(
                col()
                    .gap(2.0)
                    .child(text("training examples").font(inter(13.0, 600.0).lh(16.0)).color(text_primary()))
                    .child(small("Added by Teach mode, by chains that worked and by models other people share. 20 or more gives a noticeable change.", text_dim()).wrap()),
            ),
    );
    c = c.child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                TextInput::new(&s.ui().train_name)
                    .width(Some(180.0))
                    .placeholder("Model name")
                    .on_edit(|s: &mut S| &mut s.ui_mut().train_name)
                    .build(k)
                    .label("Model name"),
            )
            .child(if t.tools_ready == Some(false) {
                Button::new("Install training tools")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Regular)
                    .disabled(t.running)
                    .on_press(|s: &mut S| s.train_install_tools())
                    .build(k)
                    .key("hd-train-install")
            } else {
                Button::new(if t.running { "Training…" } else { "Train on this PC" })
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Regular)
                    .disabled(t.running || t.examples == 0)
                    .on_press(|s: &mut S| s.train_local())
                    .build(k)
                    .key("hd-train-local")
            })
            .child(
                Button::new("Train online (free GPU)")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Regular)
                    .disabled(t.examples == 0)
                    .on_press(|s: &mut S| s.train_online())
                    .build(k)
                    .key("hd-train-online"),
            )
            .child(
                Button::new("Share model")
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Regular)
                    .disabled(t.last_model.is_none())
                    .on_press(|s: &mut S| s.train_share())
                    .build(k)
                    .key("hd-train-share"),
            ),
    );
    if t.tools_ready == Some(false) {
        c = c.child(small("Training on this PC needs Python 3.10+ with PyTorch (about 3 GB to install). An NVIDIA GPU makes it fast; on CPU only tiny runs are practical, so Train online is the better choice there.", warn()).wrap());
    }
    if !t.log.is_empty() {
        c = c.child(
            col()
                .w_full()
                .px(12.0)
                .py(10.0)
                .radius(8.0)
                .fill(bg_code())
                .child(small(t.log.clone(), text_muted()).wrap()),
        );
    }
    if let Some(m) = &t.last_model {
        c = c.child(small(format!("Last trained: {m}. It's in On this PC; press Use to run it."), accent()).wrap());
    }
    card(
        "Train my model",
        Some("Fine-tunes a small open model (Qwen2.5 1.5B by default) on what you've taught Hacker Dive, and saves it as your own model file. It adapts an existing model; it doesn't build one from nothing."),
        c,
    )
}
