//! Reads what a GGUF file name says about the model: quantization, size, split parts and
//! whether it is a vision projector (`mmproj`). Hugging Face repos follow loose naming habits,
//! so every function here is lenient and never fails.

/// Known quantization labels, longest first so `Q4_K_M` wins over `Q4_K` and `IQ2_XXS` over `IQ2_XS`.
const QUANTS: &[&str] = &[
    "UD-Q2_K_XL", "UD-Q3_K_XL", "UD-Q4_K_XL", "UD-Q5_K_XL", "UD-Q6_K_XL", "UD-Q8_K_XL",
    "UD-IQ1_S", "UD-IQ1_M", "UD-IQ2_XXS", "UD-IQ2_M", "UD-IQ3_XXS",
    "IQ2_XXS", "IQ3_XXS", "Q4_K_XL", "Q5_K_XL", "Q6_K_XL", "Q3_K_XL", "Q2_K_XL", "Q8_K_XL",
    "IQ1_S", "IQ1_M", "IQ2_XS", "IQ2_S", "IQ2_M", "IQ3_XS", "IQ3_S", "IQ3_M", "IQ4_XS", "IQ4_NL",
    "Q2_K_S", "Q2_K_L", "Q3_K_S", "Q3_K_M", "Q3_K_L", "Q4_K_S", "Q4_K_M", "Q4_K_L", "Q5_K_S", "Q5_K_M",
    "Q5_K_L", "Q6_K_L", "Q4_0_4_4", "Q4_0_4_8", "Q4_0_8_8", "MXFP4_MOE", "MXFP4", "TQ1_0", "TQ2_0",
    "Q2_K", "Q3_K", "Q4_K", "Q5_K", "Q6_K", "Q8_K", "Q4_0", "Q4_1", "Q5_0", "Q5_1", "Q8_0",
    "BF16", "FP16", "F16", "F32", "FP32",
];

/// Quality order used to rank variants (higher = closer to the original model).
pub fn quant_quality(q: &str) -> u8 {
    let q = q.to_ascii_uppercase();
    let q = q.trim_start_matches("UD-");
    match q {
        "F32" | "FP32" => 100,
        "BF16" | "F16" | "FP16" => 95,
        "Q8_0" | "Q8_K" | "Q8_K_XL" => 90,
        "Q6_K" | "Q6_K_L" | "Q6_K_XL" => 85,
        "Q5_K_M" | "Q5_K_L" | "Q5_K_XL" => 80,
        "Q5_K_S" | "Q5_0" | "Q5_1" | "Q5_K" => 78,
        "Q4_K_M" | "Q4_K_L" | "Q4_K_XL" | "MXFP4" | "MXFP4_MOE" => 72,
        "Q4_K_S" | "Q4_0" | "Q4_1" | "Q4_K" | "IQ4_XS" | "IQ4_NL" | "Q4_0_4_4" | "Q4_0_4_8" | "Q4_0_8_8" => 68,
        "Q3_K_L" | "Q3_K_XL" => 60,
        "Q3_K_M" | "Q3_K" | "IQ3_M" | "IQ3_S" => 56,
        "Q3_K_S" | "IQ3_XS" | "IQ3_XXS" => 50,
        "Q2_K" | "Q2_K_L" | "Q2_K_XL" | "Q2_K_S" | "IQ2_M" | "IQ2_S" => 40,
        "IQ2_XS" | "IQ2_XXS" | "TQ2_0" => 32,
        "IQ1_M" | "IQ1_S" | "TQ1_0" => 20,
        _ => 50,
    }
}

/// Plain-words description of a quantization, shown beside the label.
pub fn quant_note(q: &str) -> &'static str {
    match quant_quality(q) {
        95.. => "Full quality, very large",
        90..=94 => "Near-original quality",
        80..=89 => "Excellent quality",
        72..=79 => "Best balance of size and quality",
        65..=71 => "Good quality, smaller",
        50..=64 => "Lower quality, small",
        _ => "Smallest, noticeably weaker",
    }
}

fn is_boundary(c: Option<char>) -> bool {
    match c {
        None => true,
        Some(c) => !c.is_ascii_alphanumeric(),
    }
}

/// Finds the quantization label inside a file name, e.g. `Qwen3-8B-Q4_K_M.gguf` → `Q4_K_M`.
pub fn quant_of(file_name: &str) -> Option<String> {
    let base = file_name.rsplit('/').next().unwrap_or(file_name);
    let upper = base.to_ascii_uppercase();
    let upper = upper.trim_end_matches(".GGUF");
    for q in QUANTS {
        let mut from = 0;
        while let Some(pos) = upper[from..].find(q) {
            let start = from + pos;
            let end = start + q.len();
            let before = upper[..start].chars().next_back();
            let after = upper[end..].chars().next();
            if is_boundary(before) && is_boundary(after) {
                return Some(q.to_string());
            }
            from = start + 1;
        }
    }
    None
}

/// True for a multimodal projector, the file that lets a model see screenshots.
pub fn is_mmproj(path: &str) -> bool {
    let base = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    base.contains("mmproj") || base.contains("vision-adapter") || base.contains("-projector")
}

/// Splits `Model-Q4_K_M-00001-of-00003.gguf` into (`Model-Q4_K_M`, Some((1, 3))).
pub fn split_part(path: &str) -> (String, Option<(u32, u32)>) {
    let stem = path.strip_suffix(".gguf").unwrap_or(path);
    if let Some(idx) = stem.rfind("-of-") {
        let total = &stem[idx + 4..];
        let head = &stem[..idx];
        if let Some(dash) = head.rfind('-') {
            let part = &head[dash + 1..];
            if part.len() >= 3
                && total.len() >= 3
                && part.chars().all(|c| c.is_ascii_digit())
                && total.chars().all(|c| c.is_ascii_digit())
            {
                if let (Ok(p), Ok(t)) = (part.parse(), total.parse()) {
                    return (head[..dash].to_string(), Some((p, t)));
                }
            }
        }
    }
    (stem.to_string(), None)
}

/// Guesses the parameter count in billions from a repo or file name ("8B", "0.5B", "8x7B", "30B-A3B").
pub fn params_billion(name: &str) -> Option<f32> {
    let lower = name.to_ascii_lowercase();
    let bytes: Vec<char> = lower.chars().collect();
    let mut best: Option<f32> = None;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == 'x') {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == '.') {
                i += 1;
            }
            let num: String = bytes[start..i].iter().collect();
            let unit = bytes.get(i).copied();
            let after = bytes.get(i + 1).copied();
            let end_ok = after.map(|c| !c.is_ascii_alphanumeric()).unwrap_or(true);
            let mut value = match (num.parse::<f32>(), unit) {
                (Ok(v), Some('b')) if end_ok => Some(v),
                (Ok(v), Some('m')) if end_ok => Some(v / 1000.0),
                _ => None,
            };
            // Mixture of experts written as 8x7B: total is roughly 8 * 7.
            if value.is_some() && start >= 2 && bytes[start - 1] == 'x' {
                let mut j = start - 1;
                while j > 0 && bytes[j - 1].is_ascii_digit() {
                    j -= 1;
                }
                if let Ok(n) = bytes[j..start - 1].iter().collect::<String>().parse::<f32>() {
                    value = value.map(|v| v * n);
                }
            }
            // A3B (active parameters) is not the model size, keep the larger total.
            if start > 0 && bytes[start - 1] == 'a' {
                value = None;
            }
            if let Some(v) = value {
                if v > 0.0 && v < 3000.0 {
                    best = Some(best.map_or(v, |b: f32| b.max(v)));
                }
            }
            continue;
        }
        i += 1;
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_quants() {
        assert_eq!(quant_of("Qwen3-8B-Q4_K_M.gguf").as_deref(), Some("Q4_K_M"));
        assert_eq!(quant_of("gemma-3-4b-it-q8_0.gguf").as_deref(), Some("Q8_0"));
        assert_eq!(quant_of("Model.IQ2_XXS.gguf").as_deref(), Some("IQ2_XXS"));
        assert_eq!(quant_of("Qwen3-30B-A3B-UD-Q4_K_XL.gguf").as_deref(), Some("UD-Q4_K_XL"));
        assert_eq!(quant_of("mmproj-model-f16.gguf").as_deref(), Some("F16"));
        assert_eq!(quant_of("Q4_K_M/model-Q4_K_M-00001-of-00002.gguf").as_deref(), Some("Q4_K_M"));
        assert_eq!(quant_of("plain.gguf"), None);
        assert_eq!(quant_of("gpt-oss-20b-mxfp4.gguf").as_deref(), Some("MXFP4"));
    }

    #[test]
    fn splits_parts() {
        assert_eq!(split_part("a/M-Q4_K_M-00002-of-00003.gguf"), ("a/M-Q4_K_M".to_string(), Some((2, 3))));
        assert_eq!(split_part("M-Q8_0.gguf"), ("M-Q8_0".to_string(), None));
    }

    #[test]
    fn guesses_params() {
        assert_eq!(params_billion("Qwen2.5-VL-7B-Instruct"), Some(7.0));
        assert_eq!(params_billion("Qwen2.5-0.5B-Instruct"), Some(0.5));
        assert_eq!(params_billion("gemma-3-4b-it"), Some(4.0));
        assert_eq!(params_billion("Mixtral-8x7B-v0.1"), Some(56.0));
        assert_eq!(params_billion("Qwen3-30B-A3B"), Some(30.0));
        assert_eq!(params_billion("SmolLM2-360M"), Some(0.36));
        assert_eq!(params_billion("llama"), None);
    }

    #[test]
    fn mmproj() {
        assert!(is_mmproj("mmproj-Qwen2.5-VL-3B-Instruct-f16.gguf"));
        assert!(!is_mmproj("Qwen2.5-VL-3B-Instruct-Q4_K_M.gguf"));
        assert!(quant_quality("Q8_0") > quant_quality("Q4_K_M"));
    }
}
