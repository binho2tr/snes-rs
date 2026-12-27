//! Mantém o ritmo do console, que não é o do monitor.

use std::thread;
use std::time::{Duration, Instant};

pub struct Pacer {
    period: Duration,
    next: Instant,
    frames: u32,
    measured_since: Instant,
}

impl Pacer {
    pub fn new(refresh: f64) -> Self {
        let now = Instant::now();
        Self {
            period: Duration::from_secs_f64(1.0 / refresh),
            next: now,
            frames: 0,
            measured_since: now,
        }
    }

    /// Recomeça a contar depois de uma pausa.
    pub fn restart(&mut self) {
        self.next = Instant::now();
    }

    /// Espera a hora do próximo quadro.
    pub fn wait(&mut self) {
        self.next += self.period;
        let now = Instant::now();
        if let Some(remaining) = self.next.checked_duration_since(now) {
            thread::sleep(remaining);
        } else if now - self.next > self.period * 4 {
            // Ficou para trás (janela arrastada, PC suspenso): não corre atrás.
            self.next = now;
        }
    }

    /// Quadros por segundo, uma vez por segundo. Chamar uma vez por quadro.
    pub fn measured_fps(&mut self) -> Option<f64> {
        self.frames += 1;
        let elapsed = self.measured_since.elapsed();
        if elapsed < Duration::from_secs(1) {
            return None;
        }
        let fps = f64::from(self.frames) / elapsed.as_secs_f64();
        self.frames = 0;
        self.measured_since = Instant::now();
        Some(fps)
    }
}
