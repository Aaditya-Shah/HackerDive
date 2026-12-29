//! Connects the Models page (hackerdive-ui) to the companion window: search and downloads run
//! on the app's Tokio runtime and report back through the window handle.

use super::*;
use buadive_core::LocalConfig;
use hackerdive_local::library::DownloadPlan;
use hackerdive_local::{hf, hub};
use hackerdive_ui::{HubView, ModelsHost, ModelsUi};

impl CompanionState {
    fn runtime_and_handle(&self) -> Option<(tokio::runtime::Handle, AppHandle<CompanionState>)> {
        Some((self.deps.as_ref()?.runtime.clone(), self.app_handle.clone()?))
    }

    fn models_note(&mut self, ok: bool, msg: impl Into<String>) {
        self.models_ui.note = Some((ok, msg.into()));
    }
}

/// Re-draws the window whenever downloads, the library or the engine change.
pub(super) fn watch_hub(handle: AppHandle<CompanionState>, rt: &tokio::runtime::Handle) {
    let mut rx = hub().subscribe();
    rt.spawn(async move {
        while rx.changed().await.is_ok() {
            let rev = *rx.borrow_and_update();
            handle.update(move |s, _| {
                s.local_rev = rev;
                // A finished download shows up in the provider's model list right away.
                if let Some(p) = s.providers.iter_mut().find(|p| p.kind.is_local()) {
                    p.models = buadive_providers::discovery::local_models();
                    p.signed_in = Some(p.models.len() > 1);
                }
            });
            // At most ~8 redraws a second while bytes stream in.
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
    });
}

impl ModelsHost for CompanionState {
    fn ui(&self) -> &ModelsUi {
        &self.models_ui
    }
    fn ui_mut(&mut self) -> &mut ModelsUi {
        &mut self.models_ui
    }
    fn hub_view(&self) -> HubView {
        HubView::live()
    }
    fn local(&self) -> &LocalConfig {
        &self.cfg_snapshot.local
    }
    fn local_mut(&mut self) -> &mut LocalConfig {
        &mut self.cfg_snapshot.local
    }
    fn save_local(&mut self) {
        hackerdive_local::apply_config(&self.cfg_snapshot.local);
        self.commit_config(true);
    }
    fn active_local_model(&self) -> Option<String> {
        self.cfg_snapshot.provider.is_local().then(|| self.cfg_snapshot.model.clone())
    }

    fn use_model(&mut self, key: &str) {
        if key.is_empty() {
            // Hand tasks back to an account the person already set up, if there is one.
            let fallback = self
                .providers
                .iter()
                .find(|p| !p.kind.is_local() && p.installed && p.signed_in == Some(true))
                .map(|p| p.kind.clone())
                .unwrap_or(ProviderKind::Codex);
            let id = self.cfg_snapshot.account_id(&fallback);
            self.choose_account(fallback, id);
            self.commit_config(true);
            self.models_note(true, "Tasks now go to your selected provider. Settings shows which one.");
            return;
        }
        if !self.cfg_snapshot.provider.is_local() {
            self.choose_account(ProviderKind::Local, None);
        }
        self.cfg_snapshot.model = key.to_string();
        self.model_edit = TextEdit::new(key);
        self.commit_config(true);
        if !hub().installed().is_empty() {
            self.prewarm_selected_provider();
        }
    }

    fn run_search(&mut self) {
        let Some((rt, handle)) = self.runtime_and_handle() else { return };
        let query = self.models_ui.query.text.trim().to_string();
        // A pasted link or repo id opens that repo directly.
        if query.contains('/') {
            if let Some((repo, _)) = hf::parse_repo_ref(&query) {
                self.open_repo(repo);
                return;
            }
        }
        let gguf = self.models_ui.gguf_only;
        let token = self.cfg_snapshot.local.hf_token.clone();
        self.models_ui.searching = true;
        self.models_ui.search_error = None;
        rt.spawn(async move {
            let res = hf::search(&hub().http(), &query, gguf, &token).await;
            handle.update(move |s, _| {
                s.models_ui.searching = false;
                match res {
                    Ok(hits) => s.models_ui.results = Some(hits),
                    Err(e) => s.models_ui.search_error = Some(format!("{e:#}")),
                }
            });
        });
    }

    fn open_repo(&mut self, repo: String) {
        let Some((rt, handle)) = self.runtime_and_handle() else { return };
        if self.models_ui.open_repo.as_deref() == Some(repo.as_str()) && self.models_ui.repo_files.is_some() {
            return;
        }
        let token = self.cfg_snapshot.local.hf_token.clone();
        self.models_ui.open_repo = Some(repo.clone());
        self.models_ui.repo_loading = true;
        self.models_ui.repo_error = None;
        self.models_ui.repo_files = None;
        rt.spawn(async move {
            let res = hf::repo_files(&hub().http(), &repo, &token).await;
            handle.update(move |s, _| {
                if s.models_ui.open_repo.as_deref() != Some(repo.as_str()) {
                    return;
                }
                s.models_ui.repo_loading = false;
                match res {
                    Ok(files) => {
                        let none = files.variants.is_empty();
                        s.models_ui.repo_files = Some(files);
                        if none {
                            // Original weights only (e.g. the screen agents): look for a GGUF copy.
                            let name = repo.rsplit('/').next().unwrap_or(&repo).to_string();
                            s.models_ui.query = rune::TextEdit::new(&format!("{name} GGUF"));
                            s.models_ui.gguf_only = true;
                            s.models_ui.note = Some((true, format!("{name} has no ready-to-run file in its own repo. Showing GGUF copies made by the community below.")));
                            ModelsHost::run_search(s);
                        }
                    }
                    Err(e) => s.models_ui.repo_error = Some(format!("{e:#}")),
                }
            });
        });
    }

    fn download(&mut self, repo: String, quant: String) {
        let Some((rt, handle)) = self.runtime_and_handle() else { return };
        let token = self.cfg_snapshot.local.hf_token.clone();
        let cached = self.models_ui.repo_files.clone().filter(|f| f.repo == repo);
        rt.clone().spawn(async move {
            let files = match cached {
                Some(f) => Ok(f),
                None => hf::repo_files(&hub().http(), &repo, &token).await,
            };
            let plan = files.and_then(|files| {
                let variant = files
                    .variants
                    .iter()
                    .find(|v| v.quant.eq_ignore_ascii_case(&quant))
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("{repo} no longer has a {quant} build."))?;
                Ok(DownloadPlan {
                    repo: repo.clone(),
                    variant,
                    mmproj: files.best_mmproj().cloned(),
                    params_b: files.params_b,
                    token: token.clone(),
                })
            });
            match plan {
                Ok(plan) => {
                    hub().start_download(&rt, plan);
                }
                Err(e) => handle.update(move |s, _| s.models_note(false, format!("{e:#}"))),
            }
        });
    }

    fn cancel_download(&mut self, key: String) {
        hub().cancel_download(&key);
    }

    fn clear_downloads(&mut self) {
        hub().clear_finished();
    }

    fn delete_model(&mut self, key: String) {
        let Some((rt, handle)) = self.runtime_and_handle() else { return };
        self.models_ui.confirm_delete = None;
        rt.spawn(async move {
            let res = hub().delete(&key).await;
            handle.update(move |s, _| {
                match res {
                    Ok(freed) if freed > 0 => s.models_note(true, format!("Deleted. {} freed.", hackerdive_local::fmt_bytes(freed))),
                    Ok(_) => s.models_note(true, "Removed from the list. The file itself was left where it was."),
                    Err(e) => s.models_note(false, format!("{e:#}")),
                }
                if s.cfg_snapshot.provider.is_local() && s.cfg_snapshot.model == key {
                    s.cfg_snapshot.model = "auto".into();
                    s.model_edit = TextEdit::new("auto");
                    s.commit_config(true);
                }
            });
        });
    }

    fn load_model(&mut self) {
        let Some((rt, handle)) = self.runtime_and_handle() else { return };
        let key = if self.cfg_snapshot.provider.is_local() { self.cfg_snapshot.model.clone() } else { "auto".into() };
        rt.spawn(async move {
            let res = hub().endpoint(&key, &hackerdive_local::current_engine_settings()).await;
            if let Err(e) = res {
                handle.update(move |s, _| s.models_note(false, format!("{e:#}")));
            }
        });
    }

    fn unload_model(&mut self) {
        let Some((rt, _)) = self.runtime_and_handle() else { return };
        rt.spawn(async move { hub().engine.stop().await });
    }

    fn import_model(&mut self) {
        let raw = self.models_ui.import_path.text.trim().trim_matches('"').to_string();
        if raw.is_empty() {
            self.models_note(false, "Paste the full path of a .gguf file first.");
            return;
        }
        let path = std::path::PathBuf::from(&raw);
        // A vision file next to the model is picked up automatically.
        let mmproj = path.parent().and_then(|dir| {
            std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| {
                p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gguf"))
                    && hackerdive_local::gguf_name::is_mmproj(&p.to_string_lossy())
            })
        });
        let mmproj = mmproj.filter(|m| m != &path);
        match hub().import(&path, mmproj.as_deref()) {
            Ok(m) => {
                self.models_ui.import_path = TextEdit::new("");
                self.models_note(true, format!("Added {}. It stays in its folder.", m.display()));
            }
            Err(e) => self.models_note(false, format!("{e:#}")),
        }
    }

    fn voice_rows(&self) -> Vec<hackerdive_ui::VoiceRow> {
        let active = SpeechModel::from_path(&self.cfg_snapshot.voice.stt_model_path);
        SpeechModel::ALL
            .iter()
            .map(|m| {
                let installed = m.installed_path().is_some();
                hackerdive_ui::VoiceRow {
                    title: m.label().to_string(),
                    langs: m.languages().to_string(),
                    quant: m.quant_label().to_string(),
                    size_mb: crate::install::download_mb(*m, true),
                    installed,
                    active: installed && *m == active && self.cfg_snapshot.voice.enabled,
                    selected: *m == self.speech_model,
                }
            })
            .collect()
    }

    fn voice_busy(&self) -> Option<u8> {
        self.installing
    }

    fn voice_use(&mut self, idx: usize) {
        let Some(m) = SpeechModel::ALL.get(idx).copied() else { return };
        if m == self.speech_model {
            if let Some(path) = m.installed_path() {
                self.cfg_snapshot.voice.stt_model_path = path;
                self.activate_speech_model("active");
            }
        } else {
            self.choose_speech_model(m);
        }
    }

    fn voice_download(&mut self, idx: usize) {
        let Some(m) = SpeechModel::ALL.get(idx).copied() else { return };
        if self.installing.is_some() {
            return;
        }
        self.speech_model = m;
        self.install_voice();
    }

    fn voice_delete(&mut self, idx: usize) {
        let Some(m) = SpeechModel::ALL.get(idx).copied() else { return };
        let Some(path) = m.installed_path() else { return };
        let was_active = SpeechModel::from_path(&self.cfg_snapshot.voice.stt_model_path) == m;
        if was_active {
            self.cfg_snapshot.voice.enabled = false;
            if let Some(d) = &self.deps {
                d.voice.reload(self.cfg_snapshot.voice.clone());
            }
            self.commit_config(true);
        }
        match std::fs::remove_file(&path) {
            Ok(()) => {
                if m == self.speech_model {
                    self.speech_installed = false;
                }
                self.models_note(true, format!("Deleted {}.{}", m.label(), if was_active { " Voice input is off until you pick another voice model." } else { "" }));
            }
            Err(e) => self.models_note(false, format!("Couldn't delete {}: {e}. Close anything using it and try again.", m.label())),
        }
    }

    fn talk_back(&self) -> bool {
        self.cfg_snapshot.voice.feedback_mode != buadive_core::VoiceFeedbackMode::Silent
    }

    fn skills(&self) -> Vec<hackerdive_ui::SkillRow> {
        hackerdive_local::skills::list()
            .into_iter()
            .map(|k| hackerdive_ui::SkillRow {
                words: k.body.split_whitespace().count(),
                keywords: k.keywords.join(", "),
                name: k.name,
                source: k.source,
                path: k.path.to_string_lossy().into_owned(),
            })
            .collect()
    }

    fn skill_learn(&mut self) {
        let topic = self.models_ui.skill_topic.text.trim().to_string();
        if topic.is_empty() {
            self.models_note(false, "Type the app or website to learn first, for example Blender.");
            return;
        }
        if self.models_ui.skill_busy.is_some() {
            return;
        }
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else { return };
        let cfg = self.cfg_snapshot.clone();
        self.models_ui.skill_busy = Some(topic.clone());
        let rt = deps.runtime.clone();
        rt.spawn(async move {
            let res = buadive_agent::learn_skill(&deps.harness.providers, &cfg, &topic).await;
            handle.update(move |s, _| {
                s.models_ui.skill_busy = None;
                match res {
                    Ok(_) => {
                        s.models_ui.skill_topic = rune::TextEdit::new("");
                        s.models_note(true, format!("Learned {topic}. Read it with Edit, and change or delete anything that looks wrong."));
                    }
                    Err(e) => s.models_note(false, format!("Couldn't learn {topic}: {e:#}")),
                }
            });
        });
    }

    fn skill_new(&mut self) {
        let name = self.models_ui.skill_topic.text.trim().to_string();
        let name = if name.is_empty() { "My skill".to_string() } else { name };
        let body = "Write how to do it, one step per line. For example:\n1. Open the app from the Start menu.\n2. Use File > New.\n\nKeyboard shortcuts:\n- Ctrl+S saves.\n\nScript (optional): paste a script and say where it goes.";
        match hackerdive_local::skills::save(&name, &[name.to_lowercase()], "", body) {
            Ok(p) => {
                self.models_ui.skill_topic = rune::TextEdit::new("");
                self.skill_edit(p.to_string_lossy().into_owned());
            }
            Err(e) => self.models_note(false, format!("{e:#}")),
        }
    }

    fn skill_edit(&mut self, path: String) {
        open_with_system(&path, true);
    }

    fn skill_delete(&mut self, path: String) {
        self.models_ui.confirm_skill_delete = None;
        match hackerdive_local::skills::delete(std::path::Path::new(&path)) {
            Ok(()) => self.models_note(true, "Skill deleted."),
            Err(e) => self.models_note(false, format!("{e:#}")),
        }
    }

    fn skills_folder(&mut self) {
        let dir = hackerdive_local::skills::root();
        let _ = std::fs::create_dir_all(&dir);
        open_with_system(&dir.to_string_lossy(), false);
    }

    fn set_talk_back(&mut self, on: bool) {
        self.cfg_snapshot.voice.feedback_mode =
            if on { buadive_core::VoiceFeedbackMode::Brief } else { buadive_core::VoiceFeedbackMode::Silent };
        self.commit_config(true);
    }
}

impl CompanionState {
    /// Welcome screen shortcut: choose the built-in provider, start downloading the model that
    /// suits this computer, and open the Models page so the download is visible.
    pub(super) fn start_builtin_setup(&mut self) {
        self.use_model("auto");
        self.finish_setup(false);
        self.tab = ActiveTab::Library;
        if !hub().installed().is_empty() || hub().jobs().iter().any(|j| j.active()) {
            return;
        }
        let Some((rt, handle)) = self.runtime_and_handle() else { return };
        let token = self.cfg_snapshot.local.hf_token.clone();
        self.models_note(true, "Finding the best model for this computer…");
        rt.clone().spawn(async move {
            let hw = hub().hardware();
            let starter = hackerdive_local::catalog::starter_for(&hw).repo;
            let fallback = hackerdive_local::catalog::PICKS[0].repo;
            let mut last_err = None;
            for repo in [starter, fallback] {
                match hf::repo_files(&hub().http(), repo, &token).await {
                    Ok(files) => {
                        let Some(variant) = hf::recommend(&files, &hw).cloned() else { continue };
                        let size = variant.size + files.best_mmproj().map(|m| m.size).unwrap_or(0);
                        hub().start_download(
                            &rt,
                            DownloadPlan {
                                repo: repo.to_string(),
                                variant: variant.clone(),
                                mmproj: files.best_mmproj().cloned(),
                                params_b: files.params_b,
                                token: token.clone(),
                            },
                        );
                        let msg = format!(
                            "Downloading {} ({}). It will be ready to use when the bar fills.",
                            repo.rsplit('/').next().unwrap_or(repo).trim_end_matches("-GGUF"),
                            hackerdive_local::fmt_bytes(size)
                        );
                        handle.update(move |s, _| s.models_note(true, msg));
                        return;
                    }
                    Err(e) => last_err = Some(format!("{e:#}")),
                }
            }
            let msg = last_err.unwrap_or_else(|| "No model fits this computer's memory.".into());
            handle.update(move |s, _| s.models_note(false, format!("Couldn't start the download: {msg}")));
        });
    }
}

/// Open a text file in Notepad, or a folder in Explorer.
fn open_with_system(path: &str, text_file: bool) {
    #[cfg(windows)]
    {
        let prog = if text_file { "notepad.exe" } else { "explorer.exe" };
        let _ = std::process::Command::new(prog).arg(path).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let mut c = std::process::Command::new("open");
        if text_file {
            c.arg("-t");
        }
        let _ = c.arg(path).spawn();
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (path, text_file);
    }
}
