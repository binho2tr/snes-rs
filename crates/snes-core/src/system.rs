//! Barramento e relógio do console.
//!
//! Tudo anda pelo master clock (21,477 MHz no NTSC). Cada acesso da CPU custa
//! 6, 8 ou 12 clocks e, nesse meio tempo, `advance` dispara os eventos da linha:
//! refresh da RAM, HDMA, NMI, IRQ e leitura dos controles.

use alloc::boxed::Box;
use alloc::vec;

use crate::apu::{Apu, cycle_at};
use crate::cartridge::{Cartridge, Region};
use crate::cpu::Bus;
use crate::dma::Channel;
use crate::io::{MulDiv, Pads};
use crate::ppu::{Beam, Ppu};
use crate::state::state;

/// Posições na linha, em master clocks (4 por ponto).
mod at {
    pub const NMI: u32 = 2;
    pub const HDMA_INIT: u32 = 16;
    pub const FIRST_PIXEL: u32 = 88;
    pub const AUTO_JOYPAD: u32 = 130;
    pub const REFRESH: u32 = 538;
    pub const HBLANK: u32 = 1096;
    pub const HDMA_RUN: u32 = 1104;
}
const REFRESH_CLOCKS: u32 = 40;
const AUTO_JOYPAD_CLOCKS: u64 = 4224;

#[derive(Clone)]
pub struct System {
    pub cart: Cartridge,
    pub ppu: Ppu,
    pub apu: Apu,
    pub wram: Box<[u8]>,

    /// Clocks desde o reset.
    pub clock: u64,
    /// Quadros completos: avança na entrada do vblank.
    pub frame: u64,
    pub line: u16,
    h: u32,
    field: bool,
    line_len: u32,
    next_event: u32,

    pub(crate) dma: [Channel; 8],
    pub(crate) dma_request: u8,
    pub(crate) hdma_enable: u8,
    pub(crate) hdma_init: bool,
    pub(crate) hdma_run: bool,
    dma_armed: bool,

    pub(crate) mdr: u8,
    math: MulDiv,
    pads: Pads,
    nmitimen: u8,
    wrio: u8,
    fast_rom: bool,
    h_time: u16,
    v_time: u16,
    nmi_flag: bool,
    irq_flag: bool,
    auto_joypad_end: u64,
    wram_addr: u32,
}

impl System {
    pub fn new(mut cart: Cartridge) -> Self {
        cart.power_on();
        let mut system = Self {
            cart,
            ppu: Ppu::default(),
            apu: Apu::default(),
            wram: vec![0x55; 0x2_0000].into_boxed_slice(),
            clock: 0,
            frame: 0,
            line: 0,
            h: 0,
            field: false,
            line_len: 1364,
            next_event: 0,
            dma: [Channel::default(); 8],
            dma_request: 0,
            hdma_enable: 0,
            hdma_init: false,
            hdma_run: false,
            dma_armed: false,
            mdr: 0,
            math: MulDiv::new(),
            pads: Pads::default(),
            nmitimen: 0,
            wrio: 0xff,
            fast_rom: false,
            h_time: 0x1ff,
            v_time: 0x1ff,
            nmi_flag: false,
            irq_flag: false,
            auto_joypad_end: 0,
            wram_addr: 0,
        };
        system.schedule();
        system
    }

    pub fn set_pad(&mut self, pad: usize, buttons: u16) {
        self.pads.held[pad] = buttons;
    }

    pub fn nmi_enabled(&self) -> bool {
        self.nmitimen & 0x80 != 0
    }

    /// Master clocks por segundo.
    fn frequency(&self) -> u64 {
        self.cart.header.region.frequency()
    }

    fn apu_cycle(&self) -> u64 {
        cycle_at(self.clock, self.frequency())
    }

    /// Leva o som até o instante atual.
    pub(crate) fn sync_apu(&mut self) {
        self.apu.run_until(self.apu_cycle());
    }

    /// Ponto atual da linha (0 a 339).
    pub fn dot(&self) -> u16 {
        // Os pontos 323 e 327 duram 6 clocks, menos na linha curta.
        let h = if self.line_len == 1360 {
            self.h
        } else {
            self.h - 2 * u32::from(self.h > 1292) - 2 * u32::from(self.h > 1310)
        };
        (h >> 2) as u16
    }

    /// Lê sem efeitos colaterais: só WRAM e cartucho.
    pub fn peek(&self, addr: u32) -> u8 {
        match wram_index(addr) {
            Some(index) => self.wram[index],
            None => self.cart.peek(addr).unwrap_or(0),
        }
    }

    // --- Relógio ----------------------------------------------------------

    #[inline]
    pub(crate) fn advance(&mut self, clocks: u32) {
        self.clock += u64::from(clocks);
        let mut target = self.h + clocks;
        while self.next_event <= target {
            self.h = self.next_event;
            if self.h == self.line_len {
                target -= self.line_len;
                self.h = 0;
                self.start_line();
            } else if self.h == at::REFRESH {
                // O refresh da WRAM segura a CPU.
                target += REFRESH_CLOCKS;
                self.clock += u64::from(REFRESH_CLOCKS);
            }
            self.fire_events();
            self.schedule();
        }
        self.h = target;
    }

    fn fire_events(&mut self) {
        let vblank_line = self.ppu.vblank_line();
        if Some(self.h) == self.irq_position() {
            self.irq_flag = true;
        }
        if self.line == 0 && self.h == at::HDMA_INIT {
            self.hdma_init = true;
        }
        if self.line < vblank_line && self.h == at::HBLANK {
            self.ppu.catch_up(256);
        }
        if self.line < vblank_line && self.h == at::HDMA_RUN {
            self.hdma_run = self.hdma_enable != 0;
        }
        if self.line == vblank_line {
            if self.h == at::NMI {
                self.nmi_flag = true;
                self.frame += 1;
                self.ppu.enter_vblank();
            } else if self.h == at::AUTO_JOYPAD && self.nmitimen & 1 != 0 {
                self.pads.auto_read();
                self.auto_joypad_end = self.clock + AUTO_JOYPAD_CLOCKS;
            }
        }
    }

    /// Acha o próximo evento depois de `h`. Precisa rodar de novo sempre que um
    /// registrador muda a posição da IRQ.
    fn schedule(&mut self) {
        let vblank_line = self.ppu.vblank_line();
        let mut next = self.line_len;
        let mut consider = |position: u32, applies: bool| {
            if applies && position > self.h {
                next = next.min(position);
            }
        };
        consider(at::REFRESH, true);
        consider(at::HBLANK, self.line < vblank_line);
        consider(at::HDMA_RUN, self.line < vblank_line);
        consider(at::HDMA_INIT, self.line == 0);
        consider(at::NMI, self.line == vblank_line);
        consider(at::AUTO_JOYPAD, self.line == vblank_line);
        if let Some(position) = self.irq_position() {
            consider(position, true);
        }
        self.next_event = next;
    }

    /// Onde a IRQ dos timers dispara nesta linha, se disparar.
    fn irq_position(&self) -> Option<u32> {
        let mode = self.nmitimen >> 4 & 3;
        if mode == 0 || mode & 2 != 0 && self.line != self.v_time {
            return None;
        }
        // O sinal chega à CPU alguns pontos depois do valor programado.
        match if mode & 1 != 0 { self.h_time } else { 0 } {
            0 => Some(10),
            h @ 1..=339 => Some((u32::from(h) * 4 + 14).min(self.line_len - 2)),
            _ => None,
        }
    }

    fn start_line(&mut self) {
        let pal = self.cart.header.region == Region::Pal;
        let interlace = self.ppu.interlace();
        self.line += 1;
        let lines = if pal { 312 } else { 262 } + u16::from(interlace && !self.field);
        if self.line >= lines {
            self.line = 0;
            self.field = !self.field;
            self.nmi_flag = false;
        }
        self.line_len = match (pal, interlace, self.field, self.line) {
            (false, false, true, 240) => 1360,
            (true, true, true, 311) => 1368,
            _ => 1364,
        };
        self.ppu.begin_line(self.beam());
    }

    /// Coluna da tela que o feixe está desenhando.
    fn column(&self) -> usize {
        (self.h.saturating_sub(at::FIRST_PIXEL) / 4).min(256) as usize
    }

    fn beam(&self) -> Beam {
        Beam {
            dot: self.dot(),
            line: self.line,
            vblank: self.line >= self.ppu.vblank_line(),
            field: self.field,
            pal: self.cart.header.region == Region::Pal,
        }
    }

    /// Clocks de um acesso da CPU ao endereço.
    #[inline]
    fn speed(&self, addr: u32) -> u32 {
        let bank = addr >> 16;
        let rom = if self.fast_rom && bank & 0x80 != 0 { 6 } else { 8 };
        if bank & 0x40 != 0 {
            return rom;
        }
        match addr & 0xffff {
            0x2000..=0x3fff | 0x4200..=0x5fff => 6,
            0x4000..=0x41ff => 12,
            0x8000..=0xffff => rom,
            _ => 8,
        }
    }

    /// Início de todo ciclo da CPU: é aqui que o DMA a interrompe.
    #[inline(always)]
    fn begin_cycle(&mut self, speed: u32) {
        self.math.cycle();
        if self.cart.has_processor() {
            self.cart.run_until(self.clock);
        }
        if self.dma_request != 0 || self.hdma_init || self.hdma_run {
            self.dma_cycle(speed);
        }
    }

    #[cold]
    fn dma_cycle(&mut self, speed: u32) {
        // A CPU ainda completa um ciclo depois do pedido.
        if !self.dma_armed {
            self.dma_armed = true;
            return;
        }
        self.dma_armed = false;
        let hdma_idle = self.hdma_enable == 0;
        if hdma_idle && self.dma_request == 0 {
            return self.run_hdma();
        }
        // O DMA começa num múltiplo de 8 clocks e, no fim, a CPU se realinha.
        let start = self.clock;
        self.advance(8 - (self.clock & 7) as u32);
        self.run_hdma();
        if self.dma_request != 0 {
            self.run_dma();
        }
        let elapsed = (self.clock - start) % u64::from(speed);
        self.advance(speed - elapsed as u32);
    }

    // --- Mapa de memória --------------------------------------------------

    pub(crate) fn read_memory(&mut self, addr: u32) -> u8 {
        if let Some(index) = wram_index(addr) {
            return self.wram[index];
        }
        if addr & 0x40_0000 == 0 {
            match addr & 0xffff {
                0x2100..=0x21ff => return self.read_b_bus(addr as u8),
                0x4000..=0x43ff => return self.read_register(addr & 0xffff),
                _ => {}
            }
        }
        self.cart.read(addr).unwrap_or(self.mdr)
    }

    pub(crate) fn write_memory(&mut self, addr: u32, value: u8) {
        if let Some(index) = wram_index(addr) {
            self.wram[index] = value;
            return;
        }
        if addr & 0x40_0000 == 0 {
            match addr & 0xffff {
                0x2100..=0x21ff => return self.write_b_bus(addr as u8, value),
                0x4000..=0x43ff => return self.write_register(addr & 0xffff, value),
                _ => {}
            }
        }
        self.cart.write(addr, value);
    }

    pub(crate) fn read_b_bus(&mut self, port: u8) -> u8 {
        match port {
            0x37 => {
                // SLHV: a própria leitura congela os contadores.
                if self.wrio & 0x80 != 0 {
                    self.ppu.latch_counters(self.beam());
                }
                self.mdr
            }
            0x00..=0x3f => {
                let beam = self.beam();
                self.ppu.read(u32::from(port), self.mdr, beam)
            }
            0x40..=0x7f => {
                let cycle = self.apu_cycle();
                self.apu.read(cycle, u32::from(port))
            }
            0x80 => {
                let value = self.wram[self.wram_addr as usize];
                self.wram_addr = (self.wram_addr + 1) & 0x1_ffff;
                value
            }
            _ => self.mdr,
        }
    }

    pub(crate) fn write_b_bus(&mut self, port: u8, value: u8) {
        match port {
            0x00..=0x3f => {
                self.ppu.catch_up(self.column());
                let beam = self.beam();
                self.ppu.write(u32::from(port), value, beam);
                if port == 0x33 {
                    self.schedule(); // Overscan muda a linha do vblank
                }
            }
            0x40..=0x7f => {
                let cycle = self.apu_cycle();
                self.apu.write(cycle, u32::from(port), value);
            }
            0x80 => {
                self.wram[self.wram_addr as usize] = value;
                self.wram_addr = (self.wram_addr + 1) & 0x1_ffff;
            }
            0x81..=0x83 => {
                let shift = u32::from(port - 0x81) * 8;
                self.wram_addr =
                    (self.wram_addr & !(0xff << shift) | u32::from(value) << shift) & 0x1_ffff;
            }
            _ => {}
        }
    }

    fn read_register(&mut self, addr: u32) -> u8 {
        let mdr = self.mdr;
        match addr {
            0x4016 => mdr & 0xfc | self.pads.read_serial(0),
            0x4017 => mdr & 0xe0 | 0x1c | self.pads.read_serial(1),
            0x4210 => u8::from(core::mem::take(&mut self.nmi_flag)) << 7 | mdr & 0x70 | 0x02,
            0x4211 => u8::from(core::mem::take(&mut self.irq_flag)) << 7 | mdr & 0x7f,
            0x4212 => {
                let vblank = self.line >= self.ppu.vblank_line();
                let hblank = self.h < 4 || self.h >= at::HBLANK;
                let busy = self.clock < self.auto_joypad_end;
                u8::from(vblank) << 7 | u8::from(hblank) << 6 | mdr & 0x3e | u8::from(busy)
            }
            0x4213 => self.wrio,
            0x4214..=0x421f => {
                let words = [
                    self.math.quotient,
                    self.math.product,
                    self.pads.auto[0],
                    self.pads.auto[1],
                    0,
                    0,
                ];
                words[(addr as usize - 0x4214) / 2].to_le_bytes()[addr as usize & 1]
            }
            0x4300..=0x437f => self.dma[addr as usize >> 4 & 7].read(addr).unwrap_or(mdr),
            _ => mdr,
        }
    }

    fn write_register(&mut self, addr: u32, value: u8) {
        match addr {
            0x4016 => self.pads.write_strobe(value),
            0x4200 => {
                self.nmitimen = value;
                if value & 0x30 == 0 {
                    self.irq_flag = false;
                }
            }
            0x4201 => {
                if self.wrio & !value & 0x80 != 0 {
                    self.ppu.latch_counters(self.beam());
                }
                self.wrio = value;
            }
            0x4202..=0x4206 => self.math.write(addr, value),
            0x4207 => self.h_time = self.h_time & 0x100 | u16::from(value),
            0x4208 => self.h_time = self.h_time & 0x0ff | u16::from(value & 1) << 8,
            0x4209 => self.v_time = self.v_time & 0x100 | u16::from(value),
            0x420a => self.v_time = self.v_time & 0x0ff | u16::from(value & 1) << 8,
            0x420b => self.dma_request = value,
            0x420c => self.hdma_enable = value,
            0x420d => self.fast_rom = value & 1 != 0,
            0x4300..=0x437f => self.dma[addr as usize >> 4 & 7].write(addr, value),
            _ => {}
        }
        if matches!(addr, 0x4200 | 0x4207..=0x420a) {
            self.schedule();
        }
    }
}

/// Os 128 KB em `$7E-$7F` e o espelho dos primeiros 8 KB nos bancos de sistema.
#[inline(always)]
fn wram_index(addr: u32) -> Option<usize> {
    if addr & 0xfe_0000 == 0x7e_0000 {
        Some(addr as usize & 0x1_ffff)
    } else if addr & 0x40_e000 == 0 {
        Some(addr as usize & 0x1fff)
    } else {
        None
    }
}

impl Bus for System {
    #[inline]
    fn read(&mut self, addr: u32) -> u8 {
        let speed = self.speed(addr);
        self.begin_cycle(speed);
        // O dado é amostrado 4 clocks antes do fim do ciclo.
        self.advance(speed - 4);
        self.mdr = self.read_memory(addr);
        self.advance(4);
        self.mdr
    }

    #[inline]
    fn write(&mut self, addr: u32, value: u8) {
        let speed = self.speed(addr);
        self.begin_cycle(speed);
        self.advance(speed);
        self.mdr = value;
        self.write_memory(addr, value);
    }

    #[inline]
    fn idle(&mut self) {
        self.begin_cycle(6);
        self.advance(6);
    }

    #[inline(always)]
    fn nmi_line(&self) -> bool {
        self.nmi_flag && self.nmitimen & 0x80 != 0
    }

    #[inline(always)]
    fn irq_line(&self) -> bool {
        self.irq_flag || self.cart.irq()
    }
}

state!(System {
    cart,
    ppu,
    apu,
    wram,
    clock,
    frame,
    line,
    h,
    field,
    line_len,
    next_event,
    dma,
    dma_request,
    hdma_enable,
    hdma_init,
    hdma_run,
    dma_armed,
    mdr,
    math,
    pads,
    nmitimen,
    wrio,
    fast_rom,
    h_time,
    v_time,
    nmi_flag,
    irq_flag,
    auto_joypad_end,
    wram_addr
});
