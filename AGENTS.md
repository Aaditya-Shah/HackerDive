# Driving Hacker Dive from your own AI agent

Hacker Dive can be run by another AI agent (OpenCode, Claude Code, Codex, Cursor…) in two ways:
an **MCP server** and a **command line**. Both do the same things.

## Connect (one command)

```
hackerdive connect opencode     # or: claude, codex, cursor, antigravity, all
```

This adds Hacker Dive's MCP server to that agent's config. For OpenCode it writes
`~/.config/opencode/opencode.json`:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "hackerdive": { "type": "local", "command": ["C:\\Path\\To\\HackerDive\\hackerdive.exe", "mcp"], "enabled": true }
  }
}
```

HTTP instead of stdio: `hackerdive mcp --http` listens on 127.0.0.1:8787 only and prints a
token; send `Authorization: Bearer <token>` (also saved in `%APPDATA%\HackerDive\mcp-token.txt`).

## MCP tools

| Tool | What it does |
|---|---|
| `hd_task_run {goal, wait}` | Run a desktop task from a plain goal. Big goals become chains of steps. `wait:false` returns at once |
| `hd_task_status` | Live step, current action and latest result, or the last result with its trace |
| `hd_task_stop` | Stop the running task |
| `hd_models_list` / `hd_models_picks` / `hd_models_search {query}` | See and find models |
| `hd_models_download {reference}` / `hd_models_use {key}` / `hd_models_delete {key}` | Manage models |
| `hd_skills_list` / `hd_skill_show {name}` / `hd_skill_add {name, keywords, body}` / `hd_skill_learn {topic}` / `hd_skill_delete {name}` | Skills (how-tos for apps) |
| `hd_train_status` / `hd_train_add {goal, steps}` / `hd_train_command {name}` | Training examples and the training command |
| `hd_settings_get` / `hd_settings_set {key, value}` | thinking, live_watch, talk_back, run_without_model, helpers, helper_timeout_secs, provider, model |
| `desktop_observe` / `desktop_act` / `desktop_status` / `desktop_stop` | Low-level: read the active window, do one action |

## Command line

```
hackerdive run "draw a cat in paint"            # full task, prints the step trace
hackerdive models list | picks | search qwen vl | pull ggml-org/Qwen2.5-VL-3B-Instruct-GGUF | use <key> | rm <key>
hackerdive skills list | show blender | learn blender | add "Export PNG" --keywords "blender,png" @steps.md | rm <name>
hackerdive train status | add "save in paint" "Press Ctrl+S" | command --name MyDive | run --name MyDive
hackerdive settings show | set thinking off | set helpers gemini,codex | set talk_back on
```

## Rules that stay with the person at the PC

- Steps that publish, pay, send or delete, and deleting a model or skill through MCP, show the
  Allow dialog on the PC. An agent can't turn the dialogs off (`confirm_dialogs` is read-only).
- Sign-ins pause the chain until the person signs in. Passwords are never typed by Hacker Dive.
- Tips for agents: start with `hd_settings_get` and `hd_models_list`; for long jobs use
  `hd_task_run` with `wait:false` and poll `hd_task_status` every few seconds; add a skill
  before asking for work in an app Hacker Dive doesn't know.
