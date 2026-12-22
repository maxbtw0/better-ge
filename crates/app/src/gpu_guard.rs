//! Schutz vor GPU-Fehlern: wgpu behandelt nicht abgefangene Fehler standardmäßig mit `panic!` – auch dann, wenn der
//! Treiber das Gerät zurücksetzt (z. B. VRAM voll, weil Blender gleichzeitig dieselbe Grafikkarte nutzt). Im
//! Release-Build ohne Konsole verschwand das Programm dabei kommentarlos. Stattdessen werden die Fehler geloggt und
//! ein Geräteverlust gemerkt, damit die App einen Hinweis zeigen und der Nutzer noch speichern kann.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui_wgpu::wgpu;

#[derive(Default)]
pub struct GpuHealth {
    errors: AtomicU64,
    lost: Mutex<Option<String>>,
}

impl GpuHealth {
    /// Anzahl der seit Start aufgetretenen GPU-Fehler.
    #[cfg(test)]
    pub fn error_count(&self) -> u64 {
        self.errors.load(Ordering::Relaxed)
    }

    /// Grund, falls das GPU-Gerät verloren ist (Treiber-Reset, Speicher erschöpft).
    pub fn lost(&self) -> Option<String> {
        self.lost.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// So viele Fehler werden einzeln geloggt, danach nur noch jeder tausendste (nach einem Geräteverlust schlägt
/// jeder Aufruf fehl).
const LOG_FIRST: u64 = 20;

/// Installiert Fehler- und Geräteverlust-Handler auf `device`.
pub fn install(device: &wgpu::Device) -> Arc<GpuHealth> {
    let health = Arc::new(GpuHealth::default());
    let h = health.clone();
    device.on_uncaptured_error(Arc::new(move |err: wgpu::Error| {
        let n = h.errors.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= LOG_FIRST || n % 1000 == 0 {
            tracing::error!("GPU-Fehler #{n}: {err}");
        }
    }));
    let h = health.clone();
    device.set_device_lost_callback(move |reason, msg| {
        let text = match reason {
            wgpu::DeviceLostReason::Destroyed => format!("Gerät freigegeben ({msg})"),
            _ => format!("Treiber hat das Gerät zurückgesetzt ({msg})"),
        };
        tracing::error!("GPU-Gerät verloren: {text}");
        *h.lost.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
    });
    health
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> (wgpu::Device, wgpu::Queue) {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("wgpu-Adapter");
        pollster::block_on(adapter.request_device(&Default::default())).unwrap()
    }

    /// Regression: Absturz bei laufendem Blender (GPU-Reset durch den NVIDIA-Treiber, Ereignis nvlddmkm 153).
    /// wgpu panikte im Standard-Fehlerhandler und beendete den Editor ohne Meldung.
    #[test]
    #[ignore = "benötigt wgpu-Adapter"]
    fn gpu_errors_and_device_loss_do_not_panic() {
        let (device, queue) = device();
        let health = install(&device);
        // Validierungsfehler: MAP_READ und MAP_WRITE zusammen sind ohne Zusatzfeature unzulässig.
        let _ = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ungültig"),
            size: 16,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::MAP_WRITE,
            mapped_at_creation: false,
        });
        assert!(health.error_count() >= 1, "Fehler wurde nicht gezählt");
        // Geräteverlust (wie nach einem Treiber-Reset): danach weiterarbeiten darf nicht abstürzen.
        device.destroy();
        let encoder = device.create_command_encoder(&Default::default());
        queue.submit([encoder.finish()]);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert!(health.lost().is_some(), "Geräteverlust wurde nicht gemeldet");
    }
}
