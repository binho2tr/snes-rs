//! Carga da ROM, leitura do cabeçalho e mapa de memória do cartucho.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use crate::cx4::Cx4;
use crate::dsp1::{self, Dsp1};
use crate::dsp4::{self, Dsp4};
use crate::sa1::{self, Sa1};
use crate::state::State;
use crate::superfx::{self, SuperFx};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mapping {
    LoRom,
    HiRom,
    /// LoROM com mais de 4 MB.
    ExLoRom,
    /// HiROM com mais de 4 MB.
    ExHiRom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    Ntsc,
    Pal,
}

impl Region {
    /// Master clocks por segundo.
    pub fn frequency(self) -> u64 {
        match self {
            Self::Ntsc => 21_477_272,
            Self::Pal => 21_281_370,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// Menor que um banco LoROM (32 KB).
    TooSmall,
    /// Nenhum dos endereços possíveis tem um cabeçalho plausível.
    NoHeader,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::TooSmall => "arquivo menor que 32 KB",
            Self::NoHeader => "não achei um cabeçalho de SNES válido",
        })
    }
}

impl core::error::Error for LoadError {}

#[derive(Clone, Debug)]
pub struct Header {
    pub title: String,
    pub mapping: Mapping,
    pub region: Region,
    pub fast_rom: bool,
    /// Chip especial, quando o cabeçalho indica um.
    pub coprocessor: Option<&'static str>,
    pub sram_size: usize,
    /// A RAM do cartucho sobrevive ao console desligado?
    pub battery: bool,
    /// O checksum do cabeçalho confere com o conteúdo da ROM?
    pub checksum_ok: bool,
}

impl Header {
    /// O jogo roda por completo, sem depender de um chip que ainda falta?
    pub fn is_supported(&self) -> bool {
        matches!(self.coprocessor, None | Some("SuperFX" | "SA-1" | "CX4" | "DSP-1" | "DSP-4"))
    }
}

#[derive(Clone)]
pub struct Cartridge {
    pub header: Header,
    /// ROM espelhada até uma potência de 2, para o endereço virar uma máscara.
    rom: Vec<u8>,
    /// Inclui a RAM de trabalho do SuperFX e a BW-RAM do SA-1.
    sram: Vec<u8>,
    chip: Chip,
}

/// Processador dentro do cartucho.
#[derive(Clone)]
enum Chip {
    None,
    SuperFx(Box<SuperFx>),
    Sa1(Box<Sa1>),
    Cx4(Box<Cx4>),
    Dsp1(Box<Dsp1>),
    Dsp4(Box<Dsp4>),
}

const CANDIDATES: [(usize, Mapping); 4] = [
    (0x7fc0, Mapping::LoRom),
    (0xffc0, Mapping::HiRom),
    (0x40_7fc0, Mapping::ExLoRom),
    (0x40_ffc0, Mapping::ExHiRom),
];

impl Cartridge {
    pub fn load(file: &[u8]) -> Result<Self, LoadError> {
        let data = strip_copier_header(file);
        if data.len() < 0x8000 {
            return Err(LoadError::TooSmall);
        }
        let (_, offset, mapping) = CANDIDATES
            .iter()
            .filter_map(|&(offset, mapping)| Some((score(data, offset, mapping)?, offset, mapping)))
            // Em empate fica o primeiro candidato.
            .rev()
            .max_by_key(|&(score, ..)| score)
            .ok_or(LoadError::NoHeader)?;

        // Um cabeçalho que se diz HiROM na posição do LoROM denuncia um dump
        // antigo com as metades dos bancos separadas.
        let map_mode = data[offset + 0x15];
        let (mapping, rom) = if mapping == Mapping::LoRom && map_mode & 0xef == 0x21 {
            (Mapping::HiRom, mirror_to_power_of_two(&deinterleave(data)))
        } else {
            (mapping, mirror_to_power_of_two(data))
        };
        let mut header = parse_header(&data[offset..offset + 0x40], mapping, &rom);
        match header.coprocessor {
            Some("SuperFX") => {
                // O tamanho da RAM fica no cabeçalho estendido, que só vale com o
                // código de fabricante $33.
                header.sram_size = match (data[offset + 0x1a], data[offset - 3]) {
                    (0x33, size @ 1..=7) => 1024 << size,
                    _ => 0x1_0000,
                };
            }
            Some("SA-1") => header.sram_size = header.sram_size.max(0x2000),
            _ => {}
        }
        let sram = vec![0xff; header.sram_size];
        let mut cart = Self { header, rom, sram, chip: Chip::None };
        cart.power_on();
        Ok(cart)
    }

    /// Põe o processador do cartucho no estado inicial. A RAM fica como está.
    pub(crate) fn power_on(&mut self) {
        self.chip = match self.header.coprocessor {
            Some("SuperFX") => Chip::SuperFx(Box::default()),
            Some("SA-1") => Chip::Sa1(Box::new(Sa1::new(self.header.region == Region::Pal))),
            Some("CX4") => Chip::Cx4(Box::new(Cx4::new(self.header.region.frequency()))),
            Some("DSP-1") => Chip::Dsp1(Box::default()),
            Some("DSP-4") => Chip::Dsp4(Box::default()),
            _ => Chip::None,
        };
    }

    pub(crate) fn rom(&self) -> &[u8] {
        &self.rom
    }

    /// RAM com bateria, para salvar e restaurar o `.srm`. Vazia se não houver.
    pub fn sram(&self) -> &[u8] {
        if self.header.battery { &self.sram } else { &[] }
    }

    pub fn sram_mut(&mut self) -> &mut [u8] {
        if self.header.battery { &mut self.sram } else { &mut [] }
    }

    /// O cartucho tem um processador que precisa acompanhar o relógio?
    #[inline(always)]
    pub(crate) fn has_processor(&self) -> bool {
        !matches!(self.chip, Chip::None | Chip::Dsp1(_) | Chip::Dsp4(_))
    }

    /// Avança o processador do cartucho até `clock`.
    pub(crate) fn run_until(&mut self, clock: u64) {
        match &mut self.chip {
            Chip::None | Chip::Dsp1(_) | Chip::Dsp4(_) => {}
            Chip::Cx4(cx4) => cx4.run_until(clock, &self.rom),
            Chip::SuperFx(gsu) => {
                gsu.run_until(clock, &mut superfx::Memory { rom: &self.rom, ram: &mut self.sram });
            }
            Chip::Sa1(sa1) => {
                sa1.run_until(clock, sa1::Memory { rom: &self.rom, bwram: &mut self.sram });
            }
        }
    }

    /// Nível da linha IRQ vinda do cartucho.
    #[inline(always)]
    pub(crate) fn irq(&self) -> bool {
        match &self.chip {
            Chip::None | Chip::Dsp1(_) | Chip::Dsp4(_) => false,
            Chip::Cx4(cx4) => cx4.irq(),
            Chip::SuperFx(gsu) => gsu.irq(),
            Chip::Sa1(sa1) => sa1.irq(),
        }
    }

    /// `None` é endereço sem nada conectado (open bus).
    #[inline]
    pub(crate) fn read(&mut self, addr: u32) -> Option<u8> {
        match &mut self.chip {
            Chip::SuperFx(gsu) if addr & 0x40_fc00 == 0x3000 => {
                Some(gsu.read_register(addr as u16))
            }
            Chip::Sa1(sa1) => sa1.read(addr, &self.rom, &self.sram),
            Chip::Dsp4(dsp) if dsp4::is_mapped(addr) => Some(dsp.read(addr)),
            Chip::Dsp1(dsp)
                if dsp1::map(addr, self.header.mapping, self.rom.len()) == Some(false) =>
            {
                Some(dsp.read())
            }
            _ => self.peek(addr),
        }
    }

    /// Leitura sem efeitos colaterais.
    pub(crate) fn peek(&self, addr: u32) -> Option<u8> {
        match &self.chip {
            Chip::None => {}
            Chip::SuperFx(gsu) => {
                if let Some(index) = SuperFx::map_rom(addr) {
                    return Some(if gsu.owns_rom() {
                        SuperFx::busy_vector(addr)
                    } else {
                        self.rom[index & (self.rom.len() - 1)]
                    });
                }
                let index = SuperFx::map_ram(addr).filter(|_| !gsu.owns_ram())?;
                return Some(self.sram[index & (self.sram.len() - 1)]);
            }
            Chip::Sa1(sa1) => return sa1.peek(addr, &self.rom, &self.sram),
            Chip::Cx4(cx4) => return cx4.read(addr, &self.rom),
            Chip::Dsp4(dsp) if dsp4::is_mapped(addr) => return Some(dsp.peek(addr)),
            Chip::Dsp4(_) => {}
            Chip::Dsp1(dsp) => match dsp1::map(addr, self.header.mapping, self.rom.len()) {
                Some(true) => return Some(dsp.status()),
                Some(false) => return Some(dsp.peek()),
                None => {}
            },
        }
        if let Some(index) = self.sram_index(addr) {
            return Some(self.sram[index]);
        }
        Some(self.rom[self.rom_index(addr)?])
    }

    pub(crate) fn write(&mut self, addr: u32, value: u8) {
        match &mut self.chip {
            Chip::None => {}
            Chip::SuperFx(gsu) => {
                if addr & 0x40_fc00 == 0x3000 {
                    let mut memory = superfx::Memory { rom: &self.rom, ram: &mut self.sram };
                    gsu.write_register(addr as u16, value, &mut memory);
                } else if let Some(index) = SuperFx::map_ram(addr).filter(|_| !gsu.owns_ram()) {
                    let mask = self.sram.len() - 1;
                    self.sram[index & mask] = value;
                }
                return;
            }
            Chip::Sa1(sa1) => {
                let memory = sa1::Memory { rom: &self.rom, bwram: &mut self.sram };
                return sa1.write(addr, value, memory);
            }
            Chip::Cx4(cx4) => return cx4.write(addr, value, &self.rom),
            Chip::Dsp4(dsp) if dsp4::is_mapped(addr) => return dsp.write(addr, value),
            Chip::Dsp4(_) => {}
            Chip::Dsp1(dsp) => match dsp1::map(addr, self.header.mapping, self.rom.len()) {
                Some(true) => return,
                Some(false) => return dsp.write(value),
                None => {}
            },
        }
        if let Some(index) = self.sram_index(addr) {
            self.sram[index] = value;
        }
    }

    #[inline]
    fn rom_index(&self, addr: u32) -> Option<usize> {
        let (bank, offset) = (addr >> 16, addr & 0xffff);
        let upper_half_only = bank & 0x40 == 0;
        if upper_half_only && offset < 0x8000 {
            return None;
        }
        // No LoROM a metade baixa dos bancos $70-$7D é da SRAM, haja ou não.
        let is_lorom = matches!(self.header.mapping, Mapping::LoRom | Mapping::ExLoRom);
        if is_lorom && bank & 0x70 == 0x70 && offset < 0x8000 {
            return None;
        }
        let index = match self.header.mapping {
            Mapping::LoRom => (bank & 0x7f) << 15 | offset & 0x7fff,
            Mapping::HiRom => (bank & 0x3f) << 16 | offset,
            // Nos mapas estendidos os bancos baixos veem o que passa de 4 MB.
            Mapping::ExLoRom => (!bank & 0x80) << 15 | (bank & 0x7f) << 15 | offset & 0x7fff,
            Mapping::ExHiRom => (!bank & 0x80) << 15 | (bank & 0x3f) << 16 | offset,
        };
        Some(index as usize & (self.rom.len() - 1))
    }

    #[inline]
    fn sram_index(&self, addr: u32) -> Option<usize> {
        if self.sram.is_empty() {
            return None;
        }
        let (bank, offset) = (addr >> 16, addr & 0xffff);
        let index = match self.header.mapping {
            Mapping::LoRom | Mapping::ExLoRom if bank & 0x70 == 0x70 && offset < 0x8000 => {
                (bank & 0xf) << 15 | offset
            }
            Mapping::HiRom if bank & 0x60 == 0x20 && offset & 0xe000 == 0x6000 => {
                (bank & 0x1f) << 13 | offset & 0x1fff
            }
            Mapping::ExHiRom if bank & 0xc0 == 0x80 && offset & 0xe000 == 0x6000 => {
                (bank & 0x1f) << 13 | offset & 0x1fff
            }
            _ => return None,
        };
        Some(index as usize & (self.sram.len() - 1))
    }
}

/// Nota de um possível cabeçalho; `None` se ele for impossível.
fn score(data: &[u8], offset: usize, mapping: Mapping) -> Option<i32> {
    let header = data.get(offset..offset + 0x40)?;
    let word = |i: usize| u16::from_le_bytes([header[i], header[i + 1]]);
    let reset = word(0x3c);
    // No banco 0 só há ROM a partir de $8000.
    if reset < 0x8000 {
        return None;
    }
    let mut score = 0;
    if word(0x1c) ^ word(0x1e) == 0xffff {
        score += 4;
    }
    let expected_mode = match mapping {
        Mapping::LoRom | Mapping::ExLoRom => [0x0, 0x2, 0x3],
        Mapping::HiRom => [0x1, 0x1, 0xa],
        Mapping::ExHiRom => [0x5, 0x5, 0x5],
    };
    if header[0x15] & 0xe0 == 0x20 && expected_mode.contains(&(header[0x15] & 0xf)) {
        score += 3;
    }
    // Uma ROM estendida costuma repetir o cabeçalho na metade de baixo.
    if offset >= 0x40_0000 {
        score += 1;
    }
    if (0x07..=0x0d).contains(&header[0x17]) {
        score += 1;
    }
    if header[0x18] <= 0x08 {
        score += 1;
    }
    if header[..0x15].iter().all(|&c| (0x20..0x7f).contains(&c)) {
        score += 1;
    }
    // Uma rotina de reset quase sempre começa com um destes opcodes.
    let bank = offset & !0x7fff;
    let first = data.get(bank + usize::from(reset & 0x7fff)).copied().unwrap_or(0);
    match first {
        0x78 | 0x18 | 0x38 | 0x4c | 0x5c | 0x9c | 0xc2 | 0xe2 => score += 4,
        0x20 | 0x22 | 0xa0 | 0xa2 | 0xa9 | 0xad | 0xd8 | 0xea => score += 2,
        0x00 | 0x02 | 0x42 | 0xdb | 0xff => score -= 4,
        _ => {}
    }
    Some(score)
}

fn parse_header(header: &[u8], mapping: Mapping, rom: &[u8]) -> Header {
    let title: String = header[..0x15]
        .iter()
        .map(|&c| if (0x20..0x7f).contains(&c) { c as char } else { '?' })
        .collect();
    let checksum = u16::from_le_bytes([header[0x1e], header[0x1f]]);
    let sum = rom.iter().fold(0u16, |sum, &byte| sum.wrapping_add(u16::from(byte)));
    Header {
        title: title.trim_end().into(),
        mapping,
        region: if matches!(header[0x19], 0x02..=0x0c | 0x11) { Region::Pal } else { Region::Ntsc },
        fast_rom: header[0x15] & 0x10 != 0,
        coprocessor: coprocessor(header),
        sram_size: match header[0x18] {
            size @ 1..=7 => 1024 << size,
            _ => 0,
        },
        // Sem chip, RAM no cartucho é sempre para salvar.
        battery: coprocessor(header).is_none()
            || matches!(header[0x16] & 0x0f, 0x2 | 0x5 | 0x6 | 0x9 | 0xa),
        checksum_ok: sum == checksum,
    }
}

fn coprocessor(header: &[u8]) -> Option<&'static str> {
    let (map_mode, chipset, maker) = (header[0x15], header[0x16], header[0x1a]);
    // $FF é cabeçalho em branco.
    if chipset & 0x0f < 3 || chipset == 0xff {
        return None;
    }
    Some(match (chipset >> 4, map_mode & 0x0f) {
        (0x0, _) => match (chipset, map_mode) {
            (0x03, 0x30) => "DSP-4",
            (0x05, 0x20) => "DSP-2",
            // Só se distingue do DSP-1 pelo fabricante, a Bandai.
            (0x05, 0x30) if maker == 0xb2 => "DSP-3",
            _ => "DSP-1",
        },
        (0x1, _) => "SuperFX",
        (0x2, _) => "OBC1",
        (0x3, _) => "SA-1",
        (0x4, _) => "S-DD1",
        (0x5, _) => "S-RTC",
        (0xf, 0xa) => "SPC7110",
        (0xf, _) if chipset == 0xf3 => "CX4",
        (0xf, _) => "ST01x",
        _ => "desconhecido",
    })
}

/// Tira os 512 bytes que os copiadores punham antes da ROM. O formato do Super
/// Wild Card traz também o tamanho, e aí dá para cortar sobras no fim.
fn strip_copier_header(file: &[u8]) -> &[u8] {
    if file.len() > 512 && file[8..11] == [0xaa, 0xbb, 0x04] {
        let size = usize::from(u16::from_le_bytes([file[0], file[1]])) * 0x2000;
        let data = &file[512..];
        return if size == 0 { data } else { &data[..size.min(data.len())] };
    }
    if file.len() % 1024 == 512 { &file[512..] } else { file }
}

/// Remonta um HiROM gravado com todas as metades altas dos bancos primeiro.
fn deinterleave(data: &[u8]) -> Vec<u8> {
    let (upper, lower) = data.split_at(data.len() / 0x1_0000 * 0x8000);
    lower.chunks(0x8000).zip(upper.chunks(0x8000)).flat_map(|(l, u)| [l, u].concat()).collect()
}

/// ROMs de 1,5 MB, 3 MB etc. têm a parte final repetida até completar a
/// potência de 2, que é como as linhas de endereço as enxergam.
fn mirror_to_power_of_two(data: &[u8]) -> Vec<u8> {
    let size = data.len().next_power_of_two();
    if size == data.len() {
        return data.to_vec();
    }
    let (base, rest) = data.split_at(size / 2);
    let rest = mirror_to_power_of_two(rest);
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(base);
    while out.len() < size {
        out.extend_from_slice(&rest);
    }
    out
}

/// A ROM e o cabeçalho são os do jogo já aberto.
impl State for Cartridge {
    fn save(&self, out: &mut Vec<u8>) {
        self.sram.as_slice().save(out);
        match &self.chip {
            Chip::None => {}
            Chip::SuperFx(chip) => chip.save(out),
            Chip::Sa1(chip) => chip.save(out),
            Chip::Cx4(chip) => chip.save(out),
            Chip::Dsp1(chip) => chip.save(out),
            Chip::Dsp4(chip) => chip.save(out),
        }
    }

    fn load(&mut self, input: &mut &[u8]) -> Option<()> {
        self.sram.as_mut_slice().load(input)?;
        match &mut self.chip {
            Chip::None => Some(()),
            Chip::SuperFx(chip) => chip.load(input),
            Chip::Sa1(chip) => chip.load(input),
            Chip::Cx4(chip) => chip.load(input),
            Chip::Dsp1(chip) => chip.load(input),
            Chip::Dsp4(chip) => chip.load(input),
        }
    }
}
