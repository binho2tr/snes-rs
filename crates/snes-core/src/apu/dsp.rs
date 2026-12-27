//! S-DSP: 8 vozes, eco e ruído, uma amostra estéreo a cada 32 ciclos do SPC700.
//!
//! O hardware espalha o trabalho pelos 32 ciclos; aqui a amostra sai inteira de
//! uma vez. O comportamento segue a documentação de anomie e blargg.

use super::gauss::GAUSS;
use crate::state::{state, state_enum};

mod reg {
    // Por voz: somar voz << 4.
    /// O volume direito vem logo depois.
    pub const VOL_L: usize = 0x00;
    pub const PITCH_L: usize = 0x02;
    pub const PITCH_H: usize = 0x03;
    pub const SOURCE: usize = 0x04;
    pub const ADSR1: usize = 0x05;
    pub const ADSR2: usize = 0x06;
    pub const GAIN: usize = 0x07;
    pub const ENVX: usize = 0x08;
    pub const OUTX: usize = 0x09;
    // Globais
    pub const MASTER_L: usize = 0x0c;
    pub const MASTER_R: usize = 0x1c;
    pub const ECHO_L: usize = 0x2c;
    pub const ECHO_R: usize = 0x3c;
    pub const KEY_ON: usize = 0x4c;
    pub const KEY_OFF: usize = 0x5c;
    pub const FLAGS: usize = 0x6c;
    pub const END: usize = 0x7c;
    pub const ECHO_FEEDBACK: usize = 0x0d;
    pub const PITCH_MOD: usize = 0x2d;
    pub const NOISE_ON: usize = 0x3d;
    pub const ECHO_ON: usize = 0x4d;
    pub const DIRECTORY: usize = 0x5d;
    pub const ECHO_PAGE: usize = 0x6d;
    pub const ECHO_DELAY: usize = 0x7d;
    /// Coeficientes do filtro de eco: somar índice << 4.
    pub const FIR: usize = 0x0f;
}

/// Amostras entre passos do envelope e do ruído, por taxa.
const RATES: [u16; 32] = [
    0, 2048, 1536, 1280, 1024, 768, 640, 512, 384, 320, 256, 192, 160, 128, 96, 80, 64, 48, 40, 32,
    24, 20, 16, 12, 10, 8, 6, 5, 4, 3, 2, 1,
];
/// Múltiplo comum das taxas, onde o contador recomeça.
const COUNTER_PERIOD: u16 = 30720;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    Attack,
    Decay,
    Sustain,
    #[default]
    Release,
}

#[derive(Clone, Default)]
struct Voice {
    /// Últimas 12 amostras decodificadas, em anel.
    samples: [i16; 12],
    write_at: usize,
    /// Posição na onda: 4 bits altos em amostras, 12 baixos em frações.
    position: u16,
    block: u16,
    /// Byte do bloco BRR a decodificar em seguida (1, 3, 5 ou 7).
    offset: u16,
    /// Amostras até a voz começar, depois do key on.
    start_delay: u8,
    phase: Phase,
    envelope: i32,
    /// Envelope antes do ajuste; o modo de ganho dobrado depende dele.
    raw_envelope: i32,
}

#[derive(Clone)]
pub struct Dsp {
    pub regs: [u8; 0x80],
    voices: [Voice; 8],
    counter: u16,
    noise: i16,
    /// KON e KOFF são lidos a cada duas amostras.
    odd: bool,
    key_on_written: u8,
    key_on: u8,
    key_off: u8,
    echo_offset: u16,
    echo_length: u16,
    /// Últimas 8 amostras de cada canal, para o filtro do eco.
    echo_history: [[i16; 2]; 8],
    echo_at: usize,
}

impl Default for Dsp {
    fn default() -> Self {
        let mut regs = [0; 0x80];
        regs[reg::FLAGS] = 0xe0; // Reset, mudo e sem escrever eco
        Self {
            regs,
            voices: core::array::from_fn(|_| Voice { offset: 1, ..Voice::default() }),
            counter: 0,
            noise: 0x4000,
            odd: true,
            key_on_written: 0,
            key_on: 0,
            key_off: 0,
            echo_offset: 0,
            echo_length: 0,
            echo_history: [[0; 2]; 8],
            echo_at: 0,
        }
    }
}

fn clamp16(value: i32) -> i32 {
    value.clamp(-0x8000, 0x7fff)
}

/// Produto por um volume com sinal, em 1.7.
fn scale(value: i32, volume: u8) -> i32 {
    (value * i32::from(volume as i8)) >> 7
}

fn word(ram: &[u8; 0x1_0000], addr: u16) -> u16 {
    u16::from_le_bytes([ram[usize::from(addr)], ram[usize::from(addr.wrapping_add(1))]])
}

impl Dsp {
    pub fn read(&self, addr: u8) -> u8 {
        self.regs[usize::from(addr & 0x7f)]
    }

    pub fn write(&mut self, addr: u8, value: u8) {
        // $80-$FF espelham só para leitura.
        if addr >= 0x80 {
            return;
        }
        let addr = usize::from(addr);
        self.regs[addr] = value;
        match addr {
            reg::KEY_ON => self.key_on_written = value,
            // Qualquer escrita limpa o registrador.
            reg::END => self.regs[addr] = 0,
            _ => {}
        }
    }

    /// Produz a próxima amostra, em (esquerda, direita).
    pub fn sample(&mut self, ram: &mut [u8; 0x1_0000]) -> [i16; 2] {
        self.odd = !self.odd;
        if self.odd {
            self.key_on_written &= !self.key_on;
            self.key_on = self.key_on_written;
            self.key_off = self.regs[reg::KEY_OFF];
        }
        self.counter = if self.counter == 0 { COUNTER_PERIOD - 1 } else { self.counter - 1 };
        if self.rate_elapsed(self.regs[reg::FLAGS] & 0x1f) {
            let feedback = (self.noise << 13) ^ (self.noise << 14);
            self.noise = feedback & 0x4000 | self.noise >> 1;
        }

        // Um tamanho de eco novo só vale quando o buffer recomeça.
        if self.echo_offset == 0 {
            self.echo_length = u16::from(self.regs[reg::ECHO_DELAY] & 0x0f) << 11;
        }
        self.echo_offset += 4;
        if self.echo_offset >= self.echo_length {
            self.echo_offset = 0;
        }

        let mut main = [0; 2];
        let mut echo = [0; 2];
        let mut previous = 0;
        for index in 0..8 {
            let output = self.run_voice(index, previous, ram);
            for channel in 0..2 {
                let amplitude = scale(output, self.regs[index << 4 | (reg::VOL_L + channel)]);
                main[channel] = clamp16(main[channel] + amplitude);
                if self.regs[reg::ECHO_ON] >> index & 1 != 0 {
                    echo[channel] = clamp16(echo[channel] + amplitude);
                }
            }
            previous = output;
        }
        let filtered = self.run_echo(echo, ram);

        let master = [self.regs[reg::MASTER_L], self.regs[reg::MASTER_R]];
        let wet = [self.regs[reg::ECHO_L], self.regs[reg::ECHO_R]];
        let muted = self.regs[reg::FLAGS] & 0x40 != 0;
        core::array::from_fn(|channel| {
            let dry = scale(main[channel], master[channel]) as i16;
            let echo = scale(filtered[channel], wet[channel]) as i16;
            if muted { 0 } else { dry.saturating_add(echo) }
        })
    }

    /// O contador global define quando cada taxa dá um passo.
    fn rate_elapsed(&self, rate: u8) -> bool {
        if rate == 0 {
            return false;
        }
        // As taxas em ternos (x3, x5) são defasadas entre si.
        let phase = match rate {
            30 | 31 => 0,
            _ => [536, 0, 1040][usize::from(rate % 3)],
        };
        (self.counter + phase).is_multiple_of(RATES[usize::from(rate)])
    }

    // --- Vozes ------------------------------------------------------------

    /// Avança uma voz e devolve a amostra já com envelope.
    fn run_voice(&mut self, index: usize, previous: i32, ram: &[u8; 0x1_0000]) -> i32 {
        let bit = 1u8 << index;
        let base = index << 4;
        let on = |regs: &[u8; 0x80], r: usize| regs[r] & bit != 0;

        let entry = (u16::from(self.regs[reg::DIRECTORY]) << 8)
            .wrapping_add(u16::from(self.regs[base | reg::SOURCE]) << 2);
        let pitch_bytes = [self.regs[base | reg::PITCH_L], self.regs[base | reg::PITCH_H] & 0x3f];
        let mut pitch = i32::from(u16::from_le_bytes(pitch_bytes));
        if index > 0 && on(&self.regs, reg::PITCH_MOD) {
            pitch += ((previous >> 5) * pitch) >> 10;
        }

        let starting = self.voices[index].start_delay;
        let voice = &mut self.voices[index];
        let mut header = ram[usize::from(voice.block)];
        if starting != 0 {
            if starting == 5 {
                voice.block = word(ram, entry);
                voice.offset = 1;
                voice.write_at = 0;
                header = 0;
            }
            voice.envelope = 0;
            voice.raw_envelope = 0;
            voice.start_delay -= 1;
            // Nas três amostras do meio o buffer é preenchido.
            voice.position = if voice.start_delay & 3 != 0 { 0x4000 } else { 0 };
            pitch = 0;
        }

        let wave = if on(&self.regs, reg::NOISE_ON) {
            i32::from(self.noise << 1)
        } else {
            voice.interpolate()
        };
        let output = (wave * voice.envelope) >> 11 & !1;
        self.regs[base | reg::ENVX] = (voice.envelope >> 4) as u8;
        self.regs[base | reg::OUTX] = (output >> 8) as u8;

        // Reset, ou fim de uma onda sem laço: silêncio imediato.
        if self.regs[reg::FLAGS] & 0x80 != 0 || header & 3 == 1 {
            voice.phase = Phase::Release;
            voice.envelope = 0;
        }
        if self.odd {
            if self.key_off & bit != 0 {
                voice.phase = Phase::Release;
            }
            if self.key_on & bit != 0 {
                voice.start_delay = 5;
                voice.phase = Phase::Attack;
            }
        }
        if voice.start_delay == 0 {
            self.run_envelope(index);
        }

        let voice = &mut self.voices[index];
        if voice.position >= 0x4000 {
            voice.decode(header, ram);
            voice.offset += 2;
            if voice.offset >= 9 {
                voice.offset = 1;
                if header & 1 != 0 {
                    voice.block = word(ram, entry.wrapping_add(2));
                    self.regs[reg::END] |= bit;
                } else {
                    voice.block = voice.block.wrapping_add(9);
                }
            }
        }
        voice.position = (i32::from(voice.position & 0x3fff) + pitch).min(0x7fff) as u16;
        if voice.start_delay == 5 {
            self.regs[reg::END] &= !bit;
        }
        output
    }

    fn run_envelope(&mut self, index: usize) {
        let base = index << 4;
        let [adsr1, adsr2, gain] = [reg::ADSR1, reg::ADSR2, reg::GAIN].map(|r| self.regs[base | r]);
        let voice = &mut self.voices[index];
        let mut envelope = voice.envelope;
        if voice.phase == Phase::Release {
            voice.envelope = (envelope - 8).max(0);
            return;
        }

        let exponential = |value: i32| value - 1 - ((value - 1) >> 8);
        let (rate, sustain_level) = if adsr1 & 0x80 != 0 {
            let rate = match voice.phase {
                Phase::Attack => {
                    let rate = (adsr1 & 0x0f) * 2 + 1;
                    envelope += if rate == 31 { 0x400 } else { 0x20 };
                    rate
                }
                phase => {
                    envelope = exponential(envelope);
                    if phase == Phase::Decay { (adsr1 >> 3 & 0x0e) + 0x10 } else { adsr2 & 0x1f }
                }
            };
            (rate, adsr2 >> 5)
        } else {
            let rate = match gain >> 5 {
                // Valor direto
                0..=3 => {
                    envelope = i32::from(gain) << 4;
                    31
                }
                mode => {
                    match mode {
                        4 => envelope -= 0x20,
                        5 => envelope = exponential(envelope),
                        7 if voice.raw_envelope as u32 >= 0x600 => envelope += 8,
                        _ => envelope += 0x20,
                    }
                    gain & 0x1f
                }
            };
            (rate, gain >> 5)
        };

        if voice.phase == Phase::Decay && envelope >> 8 == i32::from(sustain_level) {
            voice.phase = Phase::Sustain;
        }
        voice.raw_envelope = envelope;
        if !(0..=0x7ff).contains(&envelope) {
            envelope = envelope.clamp(0, 0x7ff);
            if voice.phase == Phase::Attack {
                voice.phase = Phase::Decay;
            }
        }
        if self.rate_elapsed(rate) {
            self.voices[index].envelope = envelope;
        }
    }

    // --- Eco --------------------------------------------------------------

    /// Lê o eco antigo da RAM, filtra, mistura com as vozes e grava de volta.
    fn run_echo(&mut self, input: [i32; 2], ram: &mut [u8; 0x1_0000]) -> [i32; 2] {
        let base = (u16::from(self.regs[reg::ECHO_PAGE]) << 8).wrapping_add(self.echo_offset);
        let address = |channel: usize| base.wrapping_add(channel as u16 * 2);

        self.echo_at = (self.echo_at + 1) & 7;
        self.echo_history[self.echo_at] =
            core::array::from_fn(|channel| word(ram, address(channel)) as i16 >> 1);
        let filtered: [i32; 2] = core::array::from_fn(|channel| {
            let tap = |i: usize| {
                // O coeficiente 0 vale para a amostra mais antiga.
                let sample = self.echo_history[(self.echo_at + 1 + i) & 7][channel];
                (i32::from(sample) * i32::from(self.regs[i << 4 | reg::FIR] as i8)) >> 6
            };
            // Só a última soma satura; as outras dão a volta.
            let partial = (0..7).map(tap).sum::<i32>() as i16;
            clamp16(i32::from(partial) + i32::from(tap(7) as i16)) & !1
        });

        if self.regs[reg::FLAGS] & 0x20 == 0 {
            for channel in 0..2 {
                let feedback = scale(filtered[channel], self.regs[reg::ECHO_FEEDBACK]) as i16;
                let value = clamp16(input[channel] + i32::from(feedback)) & !1;
                let [lo, hi] = (value as i16).to_le_bytes();
                ram[usize::from(address(channel))] = lo;
                ram[usize::from(address(channel).wrapping_add(1))] = hi;
            }
        }
        filtered
    }
}

impl Voice {
    fn interpolate(&self) -> i32 {
        let fraction = usize::from(self.position >> 4 & 0xff);
        let first = self.write_at + usize::from(self.position >> 12);
        let weights =
            [GAUSS[255 - fraction], GAUSS[511 - fraction], GAUSS[256 + fraction], GAUSS[fraction]];
        let term =
            |i: usize| (i32::from(weights[i]) * i32::from(self.samples[(first + i) % 12])) >> 11;
        // As três primeiras somas dão a volta em 16 bits; a última satura.
        let partial = (term(0) + term(1) + term(2)) as i16;
        clamp16(i32::from(partial) + term(3)) & !1
    }

    /// Decodifica 4 amostras (2 bytes) do bloco BRR atual.
    fn decode(&mut self, header: u8, ram: &[u8; 0x1_0000]) {
        let bytes = [0, 1].map(|i| ram[usize::from(self.block.wrapping_add(self.offset + i))]);
        let nibbles = u16::from_be_bytes(bytes);
        let shift = header >> 4;
        for i in 0..4 {
            let nibble = i32::from((nibbles << (i * 4)) as i16 >> 12);
            let mut sample = match shift {
                0..=12 => nibble << shift >> 1,
                // Deslocamentos inválidos só guardam o sinal.
                _ => {
                    if nibble < 0 {
                        -2048
                    } else {
                        0
                    }
                }
            };
            let old = i32::from(self.samples[(self.write_at + 11) % 12]);
            let older = i32::from(self.samples[(self.write_at + 10) % 12]) >> 1;
            sample += match header >> 2 & 3 {
                0 => 0,
                1 => (old >> 1) + (-old >> 5),
                2 => old - older + (older >> 4) + ((old * -3) >> 6),
                _ => old - older + ((old * -13) >> 7) + ((older * 3) >> 4),
            };
            self.samples[self.write_at] = (clamp16(sample) << 1) as i16;
            self.write_at = (self.write_at + 1) % 12;
        }
    }
}

state!(Voice {
    samples,
    write_at,
    position,
    block,
    offset,
    start_delay,
    phase,
    envelope,
    raw_envelope
});
state!(Dsp {
    regs,
    voices,
    counter,
    noise,
    odd,
    key_on_written,
    key_on,
    key_off,
    echo_offset,
    echo_length,
    echo_history,
    echo_at
});
state_enum!(Phase { Attack, Decay, Sustain, Release });
