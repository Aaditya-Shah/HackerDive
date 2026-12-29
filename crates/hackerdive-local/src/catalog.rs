//! A short list of well-known open models that suit a computer-use agent.
//! Files are always read live from Hugging Face, so this list only names repos.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pick {
    pub repo: &'static str,
    pub title: &'static str,
    pub blurb: &'static str,
    /// Approximate parameters in billions, used before the file list arrives.
    pub params_b: f32,
    /// Can read screenshots (ships a vision projector).
    pub vision: bool,
    pub license: &'static str,
}

pub const PICKS: &[Pick] = &[
    Pick {
        repo: "ggml-org/Qwen2.5-VL-3B-Instruct-GGUF",
        title: "Qwen2.5-VL 3B",
        blurb: "Small and quick. Sees the screen. Good first pick for 8 GB PCs.",
        params_b: 3.0,
        vision: true,
        license: "Qwen Research",
    },
    Pick {
        repo: "ggml-org/gemma-3-4b-it-GGUF",
        title: "Gemma 3 4B",
        blurb: "Google's compact model with vision. Clear, steady answers.",
        params_b: 4.0,
        vision: true,
        license: "Gemma",
    },
    Pick {
        repo: "ggml-org/Qwen3-VL-4B-Instruct-GGUF",
        title: "Qwen3-VL 4B",
        blurb: "Newer Qwen vision model, strong at reading apps and buttons.",
        params_b: 4.0,
        vision: true,
        license: "Apache-2.0",
    },
    Pick {
        repo: "ggml-org/Qwen2.5-VL-7B-Instruct-GGUF",
        title: "Qwen2.5-VL 7B",
        blurb: "More reliable on long tasks. Best with a GPU or 16 GB memory.",
        params_b: 7.0,
        vision: true,
        license: "Apache-2.0",
    },
    Pick {
        repo: "ggml-org/Qwen3-VL-8B-Instruct-GGUF",
        title: "Qwen3-VL 8B",
        blurb: "The strongest pick here for screen tasks on a mid-range GPU.",
        params_b: 8.0,
        vision: true,
        license: "Apache-2.0",
    },
    Pick {
        repo: "ggml-org/gemma-3-12b-it-GGUF",
        title: "Gemma 3 12B",
        blurb: "Bigger Gemma with vision for 12 GB+ GPUs.",
        params_b: 12.0,
        vision: true,
        license: "Gemma",
    },
    Pick {
        repo: "Qwen/Qwen3-4B-GGUF",
        title: "Qwen3 4B (text)",
        blurb: "Text only, very fast. Works from the app's control list, no screenshots.",
        params_b: 4.0,
        vision: false,
        license: "Apache-2.0",
    },
    Pick {
        repo: "Qwen/Qwen3-8B-GGUF",
        title: "Qwen3 8B (text)",
        blurb: "Text only, sharper planning than 4B.",
        params_b: 8.0,
        vision: false,
        license: "Apache-2.0",
    },
    Pick {
        repo: "ggml-org/gpt-oss-20b-GGUF",
        title: "gpt-oss 20B (text)",
        blurb: "OpenAI's open model. Strong reasoning, needs about 16 GB.",
        params_b: 21.0,
        vision: false,
        license: "Apache-2.0",
    },
];

/// The pick to suggest for a computer with this much usable memory.
pub fn starter_for(hw: &crate::hardware::Hardware) -> &'static Pick {
    let budget = hw.best_vram().max(hw.ram_total / 2);
    let gb = budget >> 30;
    let repo = match gb {
        0..=5 => "ggml-org/Qwen2.5-VL-3B-Instruct-GGUF",
        6..=9 => "ggml-org/Qwen3-VL-4B-Instruct-GGUF",
        _ => "ggml-org/Qwen3-VL-8B-Instruct-GGUF",
    };
    PICKS.iter().find(|p| p.repo == repo).unwrap_or(&PICKS[0])
}

/// Small models trained only to drive a screen: they look at a screenshot and answer with
/// one click, typing or drag at a time. Hacker Dive talks to them in their own format.
/// The official repos hold the original weights; when a repo has no GGUF build the app
/// searches Hugging Face for a GGUF copy of it.
pub const SCREEN_AGENTS: &[Pick] = &[
    Pick {
        repo: "ByteDance-Seed/UI-TARS-2B-SFT",
        title: "UI-TARS 2B",
        blurb: "ByteDance's screen agent. Clicks, types, drags and scrolls step by step.",
        params_b: 2.2,
        vision: true,
        license: "Apache-2.0",
    },
    Pick {
        repo: "showlab/ShowUI-2B",
        title: "ShowUI 2B",
        blurb: "Very light. Finds buttons and fields fast; best for short click tasks.",
        params_b: 2.2,
        vision: true,
        license: "MIT",
    },
    Pick {
        repo: "Tongyi-MAI/MAI-UI-2B",
        title: "MAI-UI 2B",
        blurb: "Alibaba Tongyi's newer screen agent, trained on desktop and phone apps.",
        params_b: 2.2,
        vision: true,
        license: "Apache-2.0",
    },
];
