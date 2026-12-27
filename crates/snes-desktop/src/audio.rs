//! Saída de som: converte a taxa do console para a da placa.
//!
//! O relógio da placa nunca bate exatamente com o do PC. A conversão varia até
//! 0,5% conforme o quanto há na fila, o que é inaudível e evita estalos.

use std::collections::VecDeque;
use std::error::Error;
use std::sync::{Arc, Mutex, PoisonError};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use snes_core::apu::SAMPLE_RATE;

type Frame = [f32; 2];
type Queue = Arc<Mutex<VecDeque<Frame>>>;

/// Som guardado na fila, em segundos. Menos que isto arrisca falhas.
const TARGET_DELAY: f64 = 0.05;
const MAX_ADJUST: f64 = 0.005;

pub struct Audio {
    _stream: Stream,
    queue: Queue,
    resampler: Resampler,
    rate: f64,
}

impl Audio {
    /// Abre a saída padrão do sistema.
    pub fn open() -> Result<Self, Box<dyn Error>> {
        let device = cpal::default_host().default_output_device().ok_or("nenhuma saída de som")?;
        let config = device.default_output_config()?;
        let format = config.sample_format();
        let config: StreamConfig = config.into();
        let rate = f64::from(config.sample_rate);
        let queue = Queue::default();
        let stream = match format {
            SampleFormat::F32 => build::<f32>(&device, config, &queue),
            SampleFormat::I16 => build::<i16>(&device, config, &queue),
            SampleFormat::I32 => build::<i32>(&device, config, &queue),
            SampleFormat::U16 => build::<u16>(&device, config, &queue),
            other => return Err(format!("formato de som não suportado: {other}").into()),
        }?;
        stream.play()?;
        Ok(Self { _stream: stream, queue, resampler: Resampler::default(), rate })
    }

    /// Enfileira as amostras de um quadro.
    pub fn push(&mut self, samples: &[[i16; 2]], volume: f32) {
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        let target = self.rate * TARGET_DELAY;
        let filled = queue.len() as f64;
        // Acelerado, ou de volta de uma pausa: descarta em vez de acumular atraso.
        if filled > target * 3.0 {
            return;
        }
        let adjust = ((target - filled) / target).clamp(-1.0, 1.0) * MAX_ADJUST;
        let step = f64::from(SAMPLE_RATE) / (self.rate * (1.0 + adjust));
        for sample in samples {
            let frame = sample.map(|value| f32::from(value) / 32768.0 * volume);
            self.resampler.push(frame, step, |frame| queue.push_back(frame));
        }
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &Device,
    config: StreamConfig,
    queue: &Queue,
) -> Result<Stream, cpal::Error> {
    let channels = usize::from(config.channels);
    let queue = Arc::clone(queue);
    let mut last = Frame::default();
    device.build_output_stream(
        config,
        move |output: &mut [T], _| {
            let mut queue = queue.lock().unwrap_or_else(PoisonError::into_inner);
            for frame in output.chunks_mut(channels) {
                // Sem dados, o último valor some aos poucos, para não estalar.
                last = queue.pop_front().unwrap_or(last.map(|value| value * 0.995));
                if let [mono] = frame {
                    *mono = T::from_sample((last[0] + last[1]) / 2.0);
                    continue;
                }
                for (i, slot) in frame.iter_mut().enumerate() {
                    *slot = T::from_sample(last.get(i).copied().unwrap_or(0.0));
                }
            }
        },
        |error| eprintln!("som: {error}"),
        None,
    )
}

/// Conversor de taxa por interpolação cúbica.
#[derive(Default)]
struct Resampler {
    history: [Frame; 4],
    /// Posição da próxima saída entre `history[1]` e `history[2]`.
    position: f64,
}

impl Resampler {
    /// `step` é quanto da entrada cada amostra de saída consome.
    fn push(&mut self, frame: Frame, step: f64, mut emit: impl FnMut(Frame)) {
        self.history.rotate_left(1);
        self.history[3] = frame;
        while self.position < 1.0 {
            let t = self.position as f32;
            emit([0, 1].map(|channel| cubic(self.history.map(|frame| frame[channel]), t)));
            self.position += step;
        }
        self.position -= 1.0;
    }
}

fn cubic([a, b, c, d]: [f32; 4], t: f32) -> f32 {
    let slope_b = (c - a) / 2.0;
    let slope_c = (d - b) / 2.0;
    let curve = 2.0 * (b - c) + slope_b + slope_c;
    let bend = 3.0 * (c - b) - 2.0 * slope_b - slope_c;
    ((curve * t + bend) * t + slope_b) * t + b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversao_mantem_a_duracao_e_a_forma() {
        let mut resampler = Resampler::default();
        let mut output = Vec::new();
        let wave = |i: f64, rate: f64| (i / rate * 440.0 * std::f64::consts::TAU).sin() as f32;
        for i in 0..SAMPLE_RATE {
            let value = wave(f64::from(i), f64::from(SAMPLE_RATE));
            let step = f64::from(SAMPLE_RATE) / 48000.0;
            resampler.push([value; 2], step, |frame| output.push(frame));
        }
        assert!(output.len().abs_diff(48000) <= 2, "{}", output.len());
        // A saída atrasa duas amostras da entrada.
        let delay = 2.0 / f64::from(SAMPLE_RATE) * 48000.0;
        for (i, frame) in output.iter().enumerate().skip(100) {
            assert!((frame[0] - wave(i as f64 - delay, 48000.0)).abs() < 0.01);
        }
    }
}
