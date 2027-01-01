# Hacker Dive: handoff (stage 1, 2026-12-28)

Hacker Dive is a fork of [BUA Dive](https://github.com/AliSharjeell/BUADive) by Ali Sharjeel (MIT; see LICENSE).
Stage 1 adds a built-in AI engine so the agent works with no account or API key.

## Done in stage 1
- Renamed to Hacker Dive: exe `hackerdive.exe`, window titles, paths (`%APPDATA%\HackerDive`, `%LOCALAPPDATA%\HackerDive`), new logo (`assets/logo.png`, `assets/cursor.png`), About page with developer links, updater points at `Aaditya-Shah/HackerDive`.
- New provider `ProviderKind::Local` ("Built-in"), now the default. It speaks the OpenAI chat format to a bundled llama.cpp server on 127.0.0.1 (random port + random key), strips screenshots for text-only models, uses JSON-grammar output (`response_format: json_object`) so small models can't send broken plans, turns thinking off at Low effort, and uses a 10-minute idle timeout. Code: `crates/buadive-providers/src/byok.rs` (`send_local`, `local_body`).
- `crates/hackerdive-local`: Hugging Face search and file listing (`hf.rs`), GGUF name parsing (quant, split parts, mmproj, params), fit estimate vs RAM/VRAM (`fit.rs`, `hardware.rs` uses DXGI on Windows), downloads with resume, retries, disk-space check and SHA-256 check against the Hub's LFS ids (`library.rs`), import of an existing .gguf, delete, engine process manager with Windows job object so the engine dies with the app (`engine.rs`), curated picks (`catalog.rs`).
- `crates/hackerdive-ui`: Models page (Active model, Downloads, On this PC, Get models with search + repo builds + Recommended, Engine settings, HF token). Renders headlessly: `cargo run -p hackerdive-ui --bin hd-ui-preview -- out_dir` (made-up demo data).
- Companion window: new "Models" nav item, Settings → Model shows "Open Models" for Built-in, welcome screen "Use a built-in model" button (downloads the starter that fits), Settings → About.
- CLI: `hackerdive models list | search | files | pull owner/repo[:QUANT] | rm KEY | ask "text"`.
- Installer copies the `engine` folder next to the app.

## How the Windows zip is built (from Linux)
- App: `cargo build --release -p buadive-app --bin hackerdive --target x86_64-pc-windows-gnu` (mingw-w64).
- Engine: llama.cpp tag v1.2.0 cross-built with mingw: `-DGGML_BACKEND_DL=ON -DGGML_CPU_ALL_VARIANTS=ON -DGGML_VULKAN=ON -DBUILD_SHARED_LIBS=ON`, a compat header for `THREAD_POWER_THROTTLING_STATE`, Vulkan headers from KhronosGroup/Vulkan-Headers and a `libvulkan-1.a` made with dlltool. `llama-server.exe` is renamed `engine\hd-engine.exe`; ship all its DLLs plus libgcc_s_seh-1, libstdc++-6, libgomp-1, libwinpthread-1.
- GitHub Actions on this account currently won't start jobs (billing / spending limit), so CI didn't run.

## Not tested yet (do these first)
1. Run on a real Windows PC: open Models, download Qwen2.5-VL 3B or Qwen3-VL 4B, press Load now, run a task.
2. Check the Vulkan GPU path loads on NVIDIA/AMD/Intel (engine log: `%LOCALAPPDATA%\HackerDive\engine.log`).
3. Confirm the curated repos in `catalog.rs` exist on Hugging Face (Qwen3-VL ggml-org repos especially); search works regardless.
4. macOS: code paths compile only on Windows here; mac needs a bundled engine in `Contents/Resources/engine` or `brew install llama.cpp`.

## Stage 2 (2026-12-29, app 3.1.0)
- No-model mode (`cfg.local.no_model` or no model downloaded): built-in commands run with no readiness check; anything that needs planning ends with a plain "needs a model" message (`local::no_model_extra`, `local::no_model_reply`, harness `no_model`). Toggle: Models > Run without a model.
- Speed fixes for the built-in model: readiness no longer sends a chat probe with an 18 s limit (a first model load often took longer and failed); context fixed at 8K with `--cache-reuse 256`; only the last 2 turns of history are sent; screenshots go to the model only with a GPU of 4 GB+ (or Apple unified memory); output locked to a JSON schema of `{steps:[{tool,args}]}` or `{done}`.
- Verified on Linux with a real llama.cpp server and a tiny test model: `cargo test -p buadive-providers --test local_engine -- --ignored` (see the file for env vars).

## Stage 3 ideas
- CUDA engine build for NVIDIA speed (needs a Windows/Linux CUDA toolchain).
- Model picker on the notch; per-task model switching; speed (tokens/s) shown after loading.
- Signed installer and a GitHub release workflow once Actions works.
- Rename internal crates `buadive-*` to `hackerdive-*`.

## Stage 3 (3.2.0)
- Screen agents: UI-TARS 2B, ShowUI 2B, MAI-UI 2B picks (catalog::SCREEN_AGENTS). Official repos have no GGUF, so opening one searches "<name> GGUF" automatically. `gui_agent.rs` drives them in their native action format (click/type/drag/scroll, up to 15 steps).
- Paint drawing templates (`templates.rs`): 18 shapes/subjects drawn with the pencil when a small model can't freehand.
- Helpers (`LocalConfig.fallback`, `fallback_timeout_secs`): when the built-in model errors, hits a limit or is slow, the step goes to the next provider in order. Set on the Models page.
- Voice card on the Models page: use, download, delete each speech model. Talk back (`talk.rs`) speaks the result with Windows' System.Speech voice when voice feedback isn't Silent.
- Not tested on a real Windows PC yet (Wine broken here). Blender/AutoCAD/CAD depend on helpers; 2B models can't do them alone.
- Next: chained goals ("set up my YouTube fully") with each step shown live, confirm before public posts or spending.

## 3.3.0: chained goals
- `chain.rs`: a big goal ("set up my YouTube fully", or several jobs joined with "then") is split into 3–8 steps by a helper, the chosen cloud provider, or the built-in engine (JSON schema). Each step runs as its own task with the whole goal as context; the notch shows "Step 2 of 5: …"; talk back speaks each result. The chain stops at the first failed step and says which.
- The planner is told to write sign-ins as "ask the user to sign in" and public posts or payments as "prepare and ask the user to confirm".

## 3.4.0: skills and sign-in pauses
- Skills (`hackerdive-local/src/skills.rs`): Markdown files in %LOCALAPPDATA%\HackerDive\skills with name/keywords/source front matter. A skill whose keyword appears in the goal is added to the system prompt (max 2,800 chars). Skills card on the Models page: Learn from docs (cloud helper writes it), Write my own (opens Notepad), Edit, Delete, Open folder.
- Auto-learn: when a goal names a known app (Blender, AutoCAD, FreeCAD, Photoshop, YouTube Studio, Google Flow…) with no skill and a cloud helper is set, Hacker Dive learns it first (`buadive_agent::learn_skill`).
- Chains pause at sign-in steps (confirm dialog: user signs in, presses Allow) and at publish/upload/confirm steps (Allow runs one short "press the final button" task; Deny stops). Passwords are never typed by the agent; upstream's protected-field block stays. Browser autofill still works in the user's own browser.

## 3.5.0: Thinking switch and multi-task
- `LocalConfig.no_thinking` (Models page > Active model > Thinking): off forces Low effort (no reasoning tokens on local models, Low effort on cloud), skips the chain planner and skill learning. Saved skills still apply.
- Chains: writing/research steps (`chain::is_text_step`) start at once in parallel through helpers/cloud/local engine (`chain::text_step`); screen steps run one at a time and get earlier results as notes. One Stop stops the whole chain.

## 3.6.0: Teach mode and Train my model
- Teach mode (`buadive-app/src/teach.rs`, Windows): low-level mouse/keyboard hooks (injected events and Hacker Dive's own window ignored), UI Automation names the clicked element; password fields and sign-in/bank windows are masked. Stop saves a skill and a training example.
- Training data: `hackerdive-local/src/training.rs` → %LOCALAPPDATA%\HackerDive\training\dataset.jsonl (chat format, goal → {"steps":[...]}). Added by Teach mode, by chains that worked, and merged from a shared model's dataset.jsonl on import.
- Trainer: `train/hd_train.py` (LoRA on Qwen2.5-1.5B-Instruct by default, merge, llama.cpp convert to GGUF, llama-quantize). `train/hd_train_colab.ipynb` for a free Colab GPU. Shipped in the zip's `train` folder; llama-quantize.exe in `engine`. App: Train my model card (install tools via pip, train locally, pack for Colab, share zip of GGUF + dataset).
- Verified here: tiny random Llama + 12 examples → LoRA (loss 5.48→4.80) → merged → GGUF → Q8_0 → llama-server answers in the learned {"steps":[...]} shape. Needs a real base model download on the user's side.

## 3.7.0: CLI and MCP for other AI agents
- `hd_api.rs`: shared operations (models, skills, training, settings, tasks). `cli_more.rs`: `hackerdive skills|train|settings`; `models use|picks` added.
- MCP (`mcp.rs`): `hd_*` tools incl. `hd_task_run` (wait or background) + `hd_task_status` polling + `hd_task_stop`. Deletes via MCP and consequential task steps show the Allow dialog; `confirm_dialogs` can't be set from the API.
- HTTP transport: loopback only, random bearer token (or HD_MCP_TOKEN), saved to %APPDATA%\HackerDive\mcp-token.txt.
- `connect opencode` now writes ~/.config/opencode/opencode.json `mcp.hackerdive` (local command). AGENTS.md documents everything.
- CLI `run` now has the confirm handler too.

## 3.8.0: live screen watching
- `buadive-agent/src/live.rs`: a thread captures the active window at 5 fps (P144 raw BGRA, ~10-25 ms), reduces it to a 48x27 brightness grid and diffs it; changes under 0.4% (cursor, clock) are ignored. Frames stay in memory only.
- Harness: from step 2 on, waits until the window has been still for 300 ms (max 2.5 s) before looking, and adds a "LIVE SCREEN:" line (how many changes, where, how long still) to the prompt.
- Screen agents (`gui_agent.rs`): wait-until-still replaces the fixed 0.6 s / 2 s pauses; history notes what moved after each action.
- Switch: Models > Active model > Live screen watching (`LocalConfig.live_watch`, default on); CLI/MCP setting `live_watch`.
- Tests for the grid/diff/summary logic pass on Linux; capture itself only runs on Windows/macOS.
