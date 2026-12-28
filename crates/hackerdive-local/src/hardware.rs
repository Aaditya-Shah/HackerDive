//! What this computer can hold: memory, graphics cards and CPU threads.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Gpu {
    pub name: String,
    /// Dedicated video memory in bytes (0 for integrated graphics that share system memory).
    pub vram: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Hardware {
    pub ram_total: u64,
    pub ram_available: u64,
    pub gpus: Vec<Gpu>,
    pub threads: usize,
    /// Apple Silicon and similar machines share one pool of memory with the GPU.
    pub unified_memory: bool,
}

impl Hardware {
    /// Largest dedicated video memory across cards.
    pub fn best_vram(&self) -> u64 {
        if self.unified_memory {
            // macOS lets the GPU use roughly two thirds of system memory by default.
            return self.ram_total / 3 * 2;
        }
        self.gpus.iter().map(|g| g.vram).max().unwrap_or(0)
    }

    pub fn best_gpu_name(&self) -> Option<&str> {
        self.gpus.iter().max_by_key(|g| g.vram).map(|g| g.name.as_str())
    }

    pub fn summary(&self) -> String {
        let ram = format!("{} memory", crate::fmt_bytes(self.ram_total));
        match (self.unified_memory, self.best_gpu_name()) {
            (true, _) => format!("{ram} shared with the GPU, {} CPU threads", self.threads),
            (false, Some(name)) if self.best_vram() > 0 => format!(
                "{ram}, {name} with {} video memory, {} CPU threads",
                crate::fmt_bytes(self.best_vram()),
                self.threads
            ),
            _ => format!("{ram}, no dedicated GPU found, {} CPU threads", self.threads),
        }
    }
}

pub fn detect() -> Hardware {
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let (ram_total, ram_available) = memory();
    Hardware {
        ram_total,
        ram_available,
        gpus: gpus(),
        threads,
        unified_memory: cfg!(all(target_os = "macos", target_arch = "aarch64")),
    }
}

#[cfg(windows)]
fn memory() -> (u64, u64) {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut st = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe {
        if GlobalMemoryStatusEx(&mut st).is_ok() {
            return (st.ullTotalPhys, st.ullAvailPhys);
        }
    }
    (8 << 30, 4 << 30)
}

#[cfg(target_os = "macos")]
fn memory() -> (u64, u64) {
    let total = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().ok())
        .unwrap_or(8 << 30);
    // vm_stat reports free + inactive pages; treat those as available.
    let avail = std::process::Command::new("/usr/bin/vm_stat")
        .output()
        .ok()
        .map(|o| {
            let text = String::from_utf8_lossy(&o.stdout).to_string();
            let page = text
                .split("page size of ")
                .nth(1)
                .and_then(|r| r.split_whitespace().next())
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(16384);
            let pages: u64 = text
                .lines()
                .filter(|l| l.starts_with("Pages free") || l.starts_with("Pages inactive") || l.starts_with("Pages speculative"))
                .filter_map(|l| l.split(':').nth(1))
                .filter_map(|n| n.trim().trim_end_matches('.').parse::<u64>().ok())
                .sum();
            pages * page
        })
        .unwrap_or(total / 2);
    (total, avail.min(total))
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn memory() -> (u64, u64) {
    let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let field = |name: &str| {
        text.lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|n| n.parse::<u64>().ok())
            .map(|kb| kb * 1024)
    };
    let total = field("MemTotal:").unwrap_or(8 << 30);
    (total, field("MemAvailable:").unwrap_or(total / 2))
}

#[cfg(windows)]
fn gpus() -> Vec<Gpu> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
    let mut out = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return out };
        let mut i = 0;
        while let Ok(adapter) = factory.EnumAdapters1(i) {
            i += 1;
            let Ok(desc) = adapter.GetDesc1() else { continue };
            if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
                continue;
            }
            let len = desc.Description.iter().position(|c| *c == 0).unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..len]);
            if name.contains("Microsoft Basic Render") {
                continue;
            }
            out.push(Gpu { name, vram: desc.DedicatedVideoMemory as u64 });
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn gpus() -> Vec<Gpu> {
    vec![Gpu { name: "Apple GPU (Metal)".into(), vram: 0 }]
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn gpus() -> Vec<Gpu> {
    Vec::new()
}
