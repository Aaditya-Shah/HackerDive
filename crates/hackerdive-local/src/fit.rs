//! Estimates whether a model will run on this computer before anything is downloaded.
//! The numbers are estimates: real use depends on context length and other open apps.

use crate::hardware::Hardware;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FitLevel {
    /// Everything fits in video memory.
    Gpu,
    /// Split between GPU and system memory.
    Mixed,
    /// Runs on the processor only.
    Cpu,
    /// Fits, but only with most other apps closed.
    Tight,
    /// Larger than this computer's memory.
    TooBig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FitEstimate {
    pub level: FitLevel,
    /// Estimated memory the model needs while running, in bytes.
    pub needed: u64,
    pub label: &'static str,
    pub detail: String,
}

impl FitLevel {
    pub fn runs(self) -> bool {
        !matches!(self, FitLevel::TooBig)
    }
    pub fn rank(self) -> u8 {
        match self {
            FitLevel::Gpu => 4,
            FitLevel::Mixed => 3,
            FitLevel::Cpu => 2,
            FitLevel::Tight => 1,
            FitLevel::TooBig => 0,
        }
    }
}

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// Memory needed to run: weights + vision projector + working memory for an 8K context.
pub fn needed_bytes(weights: u64, mmproj: u64, params_b: Option<f32>) -> u64 {
    let params = params_b.map(|p| p as f64).unwrap_or_else(|| {
        // About 0.6 bytes per parameter at 4-5 bits, so size / 0.6 is a fair guess.
        weights as f64 / GB / 0.6
    });
    let kv = (params * 0.12).clamp(0.25, 4.0) * GB;
    let overhead = 0.6 * GB;
    weights + mmproj + (kv + overhead) as u64
}

pub fn estimate(hw: &Hardware, weights: u64, mmproj: u64, params_b: Option<f32>) -> FitEstimate {
    let needed = needed_bytes(weights, mmproj, params_b);
    let vram = hw.best_vram();
    let free_ram = hw.ram_available.max(hw.ram_total / 4);
    let n = needed as f64;
    let (level, label) = if hw.unified_memory {
        if n <= vram as f64 * 0.9 {
            (FitLevel::Gpu, "Runs fast on this Mac")
        } else if n <= hw.ram_total as f64 * 0.85 {
            (FitLevel::Tight, "Runs if you close other apps")
        } else {
            (FitLevel::TooBig, "Too big for this Mac")
        }
    } else if vram > 0 && n <= vram as f64 * 0.92 {
        (FitLevel::Gpu, "Runs fast on your GPU")
    } else if vram > 0 && n <= vram as f64 + free_ram as f64 * 0.8 {
        (FitLevel::Mixed, "Runs on GPU + memory")
    } else if n <= free_ram as f64 * 0.85 {
        (FitLevel::Cpu, "Runs on your CPU (slower)")
    } else if n <= hw.ram_total as f64 * 0.9 {
        (FitLevel::Tight, "Runs if you close other apps")
    } else {
        (FitLevel::TooBig, "Too big for this PC")
    };
    let detail = format!(
        "Needs about {} while running. This PC has {} memory{}.",
        crate::fmt_bytes(needed),
        crate::fmt_bytes(hw.ram_total),
        if hw.unified_memory || vram == 0 {
            String::new()
        } else {
            format!(" and {} video memory", crate::fmt_bytes(vram))
        }
    );
    FitEstimate { level, needed, label, detail }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::{Gpu, Hardware};

    fn pc(ram_gb: u64, vram_gb: u64) -> Hardware {
        Hardware {
            ram_total: ram_gb << 30,
            ram_available: (ram_gb << 30) / 2,
            gpus: if vram_gb > 0 { vec![Gpu { name: "Test GPU".into(), vram: vram_gb << 30 }] } else { vec![] },
            threads: 8,
            unified_memory: false,
        }
    }

    #[test]
    fn small_model_on_gpu() {
        let e = estimate(&pc(16, 8), 2 << 30, 600 << 20, Some(3.0));
        assert_eq!(e.level, FitLevel::Gpu);
    }

    #[test]
    fn seven_b_without_gpu_runs_on_cpu() {
        let e = estimate(&pc(16, 0), (45 << 30) / 10, 0, Some(7.0));
        assert_eq!(e.level, FitLevel::Cpu);
    }

    #[test]
    fn seventy_b_is_too_big_for_16gb() {
        let e = estimate(&pc(16, 8), 40 << 30, 0, Some(70.0));
        assert_eq!(e.level, FitLevel::TooBig);
        assert!(!e.level.runs());
    }
}
