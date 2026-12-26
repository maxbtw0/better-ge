//! Speicherverbrauch für `--bench`: Prozess (wie im Task-Manager) und GPU-Allocator getrennt.

use eframe::egui_wgpu::wgpu;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MemStats {
    /// Physisch belegter Arbeitsspeicher des Prozesses.
    pub working_set: u64,
    /// Zugesicherter privater Speicher (inkl. Upload-Heaps des Treibers).
    pub private: u64,
    /// Vom GPU-Allocator belegt bzw. in Blöcken reserviert.
    pub gpu_used: u64,
    pub gpu_reserved: u64,
    /// Davon Upload-Puffer (`(wgpu internal) Staging`).
    pub staging: u64,
}

impl MemStats {
    pub fn now(device: Option<&wgpu::Device>) -> Self {
        let (working_set, private) = process().unwrap_or_default();
        let mut s = Self { working_set, private, ..Default::default() };
        if let Some(r) = device.and_then(|d| d.generate_allocator_report()) {
            s.gpu_used = r.total_allocated_bytes;
            s.gpu_reserved = r.total_reserved_bytes;
            s.staging = r.allocations.iter().filter(|a| a.name.contains("Staging")).map(|a| a.size).sum();
        }
        s
    }
}

impl std::fmt::Display for MemStats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mb = |b: u64| b >> 20;
        write!(
            f,
            "{}", t!("Working set {} MiB, private {} MiB, GPU used {} MiB / reserved {} MiB (staging {} MiB)",
            mb(self.working_set), mb(self.private), mb(self.gpu_used), mb(self.gpu_reserved), mb(self.staging)
        ))
    }
}

/// (Arbeitssatz, privat) in Bytes.
#[cfg(windows)]
fn process() -> Option<(u64, u64)> {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of_val(&c) as u32;
    // SAFETY: `c` ist die von der API erwartete erweiterte Struktur, `cb` nennt ihre Größe.
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut c).cast::<PROCESS_MEMORY_COUNTERS>(), c.cb) };
    (ok != 0).then_some((c.WorkingSetSize as u64, c.PrivateUsage as u64))
}

#[cfg(not(windows))]
fn process() -> Option<(u64, u64)> {
    None
}
