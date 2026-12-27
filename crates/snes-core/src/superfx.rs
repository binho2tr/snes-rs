//! SuperFX (GSU): processador RISC no cartucho, com instruções de desenho.
//!
//! Tem o relógio principal do console e avança junto com a CPU. Quando ele usa a
//! ROM ou a RAM do cartucho, a CPU perde o acesso a elas.

use crate::state::state;
mod flag {
    pub const Z: u16 = 1 << 1;
    pub const CY: u16 = 1 << 2;
    pub const S: u16 = 1 << 3;
    pub const OV: u16 = 1 << 4;
    /// Em execução.
    pub const GO: u16 = 1 << 5;
    /// O buffer da ROM ainda está carregando.
    pub const R: u16 = 1 << 6;
    pub const ALT1: u16 = 1 << 8;
    pub const ALT2: u16 = 1 << 9;
    /// O próximo TO ou FROM vira uma cópia (prefixo WITH).
    pub const B: u16 = 1 << 12;
    pub const IRQ: u16 = 1 << 15;
}

mod por {
    /// Desenha também a cor 0.
    pub const OPAQUE: u8 = 0x01;
    pub const DITHER: u8 = 0x02;
    pub const HIGH_NIBBLE: u8 = 0x04;
    pub const FREEZE_HIGH: u8 = 0x08;
    /// Tiles na disposição de sprites.
    pub const OBJ: u8 = 0x10;
}

const NOP: u8 = 0x01;

/// ROM e RAM do cartucho, com tamanhos em potência de 2.
pub(crate) struct Memory<'a> {
    pub rom: &'a [u8],
    pub ram: &'a mut [u8],
}

/// Oito pixels de uma linha de tile, à espera de ir para a RAM.
#[derive(Clone, Copy, Default)]
struct PixelRow {
    /// `y * 32 + x / 8`
    position: u16,
    pixels: [u8; 8],
    /// Um bit por pixel já desenhado.
    pending: u8,
}

#[derive(Clone)]
pub(crate) struct SuperFx {
    r: [u16; 16],
    sfr: u16,
    program_bank: u8,
    rom_bank: u8,
    ram_bank: u8,
    /// Endereço no início da cache.
    cache_base: u16,
    cache: [u8; 512],
    /// Um bit por linha de 16 bytes já carregada.
    cache_valid: u32,
    screen_base: u8,
    screen_mode: u8,
    color: u8,
    plot_options: u8,
    config: u8,
    /// 21 MHz em vez de 10,7.
    fast: bool,
    /// Registradores dos prefixos TO, FROM e WITH.
    source: usize,
    dest: usize,
    /// Byte já buscado, que é o próximo a executar.
    pipeline: u8,
    /// A instrução atual escreveu em R15 (salto).
    jumped: bool,
    ram_addr: u16,
    rom_data: u8,
    /// Clocks até o buffer da ROM ficar pronto.
    rom_wait: u32,
    ram_wait: u32,
    ram_write: (usize, u8),
    rows: [PixelRow; 2],
    write_latch: u8,
    clock: u64,
}

impl Default for SuperFx {
    fn default() -> Self {
        Self {
            r: [0; 16],
            sfr: 0,
            program_bank: 0,
            rom_bank: 0,
            ram_bank: 0,
            cache_base: 0,
            cache: [0; 512],
            cache_valid: 0,
            screen_base: 0,
            screen_mode: 0,
            color: 0,
            plot_options: 0,
            config: 0,
            fast: false,
            source: 0,
            dest: 0,
            pipeline: NOP,
            jumped: false,
            ram_addr: 0,
            rom_data: 0,
            rom_wait: 0,
            ram_wait: 0,
            ram_write: (0, 0),
            rows: [PixelRow::default(); 2],
            write_latch: 0,
            clock: 0,
        }
    }
}

/// Posição na ROM vista pelos bancos `$00-$3F` (LoROM) e `$40-$5F` (linear).
fn rom_offset(bank: u8, addr: u16) -> usize {
    if bank & 0x40 == 0 {
        usize::from(bank & 0x3f) << 15 | usize::from(addr & 0x7fff)
    } else {
        usize::from(bank & 0x1f) << 16 | usize::from(addr)
    }
}

impl SuperFx {
    // --- Lado da CPU principal --------------------------------------------

    pub fn irq(&self) -> bool {
        self.sfr & flag::IRQ != 0
    }

    pub fn running(&self) -> bool {
        self.sfr & flag::GO != 0
    }

    /// Endereço de ROM do lado da CPU, para `$00-$3F:8000` e `$40-$5F`.
    pub fn map_rom(addr: u32) -> Option<usize> {
        let (bank, offset) = ((addr >> 16) as u8 & 0x7f, addr as u16);
        match bank {
            0x00..=0x3f if offset >= 0x8000 => Some(rom_offset(bank, offset)),
            0x40..=0x5f => Some(rom_offset(bank, offset)),
            _ => None,
        }
    }

    pub fn map_ram(addr: u32) -> Option<usize> {
        let (bank, offset) = (addr >> 16 & 0x7f, addr as usize & 0xffff);
        match bank {
            0x00..=0x3f if offset & 0xe000 == 0x6000 => Some(offset & 0x1fff),
            0x70 | 0x71 => Some((bank as usize & 1) << 16 | offset),
            _ => None,
        }
    }

    pub fn owns_rom(&self) -> bool {
        self.running() && self.screen_mode & 0x10 != 0
    }

    pub fn owns_ram(&self) -> bool {
        self.running() && self.screen_mode & 0x08 != 0
    }

    /// O que a CPU lê da ROM enquanto o SuperFX a usa: vetores que apontam para a
    /// WRAM, onde os jogos deixam rotinas de interrupção.
    pub fn busy_vector(addr: u32) -> u8 {
        match addr & 0xf {
            0x4 => 0x04,
            0xa => 0x08,
            0xe => 0x0c,
            low => low as u8 & 1,
        }
    }

    pub fn read_register(&mut self, addr: u16) -> u8 {
        match addr & 0x3ff {
            offset @ 0x100..=0x2ff => self.cache[self.cache_index(offset)],
            offset @ 0x00..=0x1f => {
                self.r[usize::from(offset / 2)].to_le_bytes()[usize::from(offset & 1)]
            }
            0x30 => self.sfr as u8,
            0x31 => {
                let value = (self.sfr >> 8) as u8;
                self.sfr &= !flag::IRQ;
                value
            }
            0x34 => self.program_bank,
            0x36 => self.rom_bank,
            0x3b => 0x04, // Versão do chip
            0x3c => self.ram_bank,
            0x3e => self.cache_base as u8,
            0x3f => (self.cache_base >> 8) as u8,
            _ => 0,
        }
    }

    pub fn write_register(&mut self, addr: u16, value: u8, memory: &mut Memory) {
        match addr & 0x3ff {
            offset @ 0x100..=0x2ff => {
                let index = self.cache_index(offset);
                self.cache[index] = value;
                // A linha passa a valer quando o último byte dela chega.
                if index & 15 == 15 {
                    self.cache_valid |= 1 << (index >> 4);
                }
            }
            offset @ 0x00..=0x1f => {
                if offset & 1 == 0 {
                    self.write_latch = value;
                    return;
                }
                let register = usize::from(offset / 2);
                self.r[register] = u16::from_le_bytes([self.write_latch, value]);
                if register == 14 {
                    self.load_rom_buffer(memory);
                }
                if register == 15 {
                    self.sfr |= flag::GO;
                }
            }
            0x30 => {
                let was_running = self.running();
                self.sfr = self.sfr & 0xff00 | u16::from(value);
                if was_running && !self.running() {
                    self.cache_base = 0;
                    self.cache_valid = 0;
                }
            }
            0x31 => self.sfr = self.sfr & 0x00ff | u16::from(value) << 8,
            0x34 => {
                self.program_bank = value & 0x7f;
                self.cache_valid = 0;
            }
            0x37 => self.config = value,
            0x38 => self.screen_base = value,
            0x39 => self.fast = value & 1 != 0,
            0x3a => self.screen_mode = value,
            _ => {}
        }
    }

    fn cache_index(&self, offset: u16) -> usize {
        usize::from((offset - 0x100).wrapping_add(self.cache_base) & 0x1ff)
    }

    // --- Relógio e memória ------------------------------------------------

    /// Executa até o instante `clock` do console.
    pub fn run_until(&mut self, clock: u64, memory: &mut Memory) {
        while self.clock < clock {
            if !self.running() {
                // Parado, os acessos já pedidos ainda terminam.
                self.finish_rom(memory);
                self.finish_ram(memory);
                self.clock = clock;
                return;
            }
            let opcode = self.pipeline;
            self.jumped = false;
            self.pipeline = self.read_opcode(self.r[15], memory);
            self.execute(opcode, memory);
            if !self.jumped {
                self.r[15] = self.r[15].wrapping_add(1);
            }
        }
    }

    fn step(&mut self, clocks: u32, memory: &mut Memory) {
        self.clock += u64::from(clocks);
        if self.rom_wait != 0 {
            self.rom_wait = self.rom_wait.saturating_sub(clocks);
            if self.rom_wait == 0 {
                self.sfr &= !flag::R;
                self.rom_data = self.read_bus(self.rom_bank, self.r[14], memory);
            }
        }
        if self.ram_wait != 0 {
            self.ram_wait = self.ram_wait.saturating_sub(clocks);
            if self.ram_wait == 0 {
                let (index, value) = self.ram_write;
                memory.ram[index] = value;
            }
        }
    }

    /// Clocks de um ciclo interno.
    fn cycle(&self) -> u32 {
        if self.fast { 1 } else { 2 }
    }

    /// Clocks de um acesso à ROM ou à RAM.
    fn access(&self) -> u32 {
        if self.fast { 5 } else { 6 }
    }

    fn read_bus(&self, bank: u8, addr: u16, memory: &Memory) -> u8 {
        if bank < 0x60 {
            memory.rom[rom_offset(bank, addr) & (memory.rom.len() - 1)]
        } else {
            let index = usize::from(bank & 1) << 16 | usize::from(addr);
            memory.ram[index & (memory.ram.len() - 1)]
        }
    }

    fn finish_rom(&mut self, memory: &mut Memory) {
        if self.rom_wait != 0 {
            self.step(self.rom_wait, memory);
        }
    }

    fn finish_ram(&mut self, memory: &mut Memory) {
        if self.ram_wait != 0 {
            self.step(self.ram_wait, memory);
        }
    }

    fn read_opcode(&mut self, addr: u16, memory: &mut Memory) -> u8 {
        let offset = addr.wrapping_sub(self.cache_base);
        if offset < 512 {
            let line = offset >> 4;
            if self.cache_valid >> line & 1 == 0 {
                let start = line << 4;
                for i in 0..16 {
                    self.step(self.access(), memory);
                    let source = self.cache_base.wrapping_add(start + i);
                    self.cache[usize::from(start + i)] =
                        self.read_bus(self.program_bank, source, memory);
                }
                self.cache_valid |= 1 << line;
            } else {
                self.step(self.cycle(), memory);
            }
            return self.cache[usize::from(offset)];
        }
        if self.program_bank < 0x60 {
            self.finish_rom(memory);
        } else {
            self.finish_ram(memory);
        }
        self.step(self.access(), memory);
        self.read_bus(self.program_bank, addr, memory)
    }

    /// Consome um byte de operando.
    fn operand(&mut self, memory: &mut Memory) -> u8 {
        let value = self.pipeline;
        self.r[15] = self.r[15].wrapping_add(1);
        self.pipeline = self.read_opcode(self.r[15], memory);
        value
    }

    fn operand16(&mut self, memory: &mut Memory) -> u16 {
        let low = self.operand(memory);
        u16::from_le_bytes([low, self.operand(memory)])
    }

    fn load_rom_buffer(&mut self, _memory: &mut Memory) {
        self.sfr |= flag::R;
        self.rom_wait = self.access();
    }

    fn rom_buffer(&mut self, memory: &mut Memory) -> u8 {
        self.finish_rom(memory);
        self.rom_data
    }

    fn ram_index(&self, addr: u16, memory: &Memory) -> usize {
        (usize::from(self.ram_bank) << 16 | usize::from(addr)) & (memory.ram.len() - 1)
    }

    fn read_ram(&mut self, addr: u16, memory: &mut Memory) -> u8 {
        self.finish_ram(memory);
        self.step(self.access(), memory);
        memory.ram[self.ram_index(addr, memory)]
    }

    fn write_ram(&mut self, addr: u16, value: u8, memory: &mut Memory) {
        self.finish_ram(memory);
        self.ram_wait = self.access();
        self.ram_write = (self.ram_index(addr, memory), value);
    }

    /// Palavra na RAM: o segundo byte fica no endereço com o bit 0 invertido.
    fn read_ram16(&mut self, addr: u16, memory: &mut Memory) -> u16 {
        let low = self.read_ram(addr, memory);
        u16::from_le_bytes([low, self.read_ram(addr ^ 1, memory)])
    }

    fn write_ram16(&mut self, addr: u16, value: u16, memory: &mut Memory) {
        self.write_ram(addr, value as u8, memory);
        self.write_ram(addr ^ 1, (value >> 8) as u8, memory);
    }

    // --- Registradores e flags --------------------------------------------

    fn is(&self, mask: u16) -> bool {
        self.sfr & mask != 0
    }

    fn set_flag(&mut self, mask: u16, on: bool) {
        self.sfr = if on { self.sfr | mask } else { self.sfr & !mask };
    }

    fn set_zs(&mut self, value: u16) {
        self.set_flag(flag::Z, value == 0);
        self.set_flag(flag::S, value & 0x8000 != 0);
    }

    fn set_register(&mut self, index: usize, value: u16, memory: &mut Memory) {
        self.r[index] = value;
        match index {
            14 => self.load_rom_buffer(memory),
            15 => self.jumped = true,
            _ => {}
        }
    }

    fn sr(&self) -> u16 {
        self.r[self.source]
    }

    /// Escreve no destino, com Z e S de 16 bits.
    fn result(&mut self, value: u16, memory: &mut Memory) {
        self.set_zs(value);
        self.set_register(self.dest, value, memory);
    }

    /// Resultado de 8 bits: S vem do bit 7.
    fn result8(&mut self, value: u16, memory: &mut Memory) {
        self.set_flag(flag::Z, value == 0);
        self.set_flag(flag::S, value & 0x80 != 0);
        self.set_register(self.dest, value, memory);
    }

    /// Prefixos valem só para a instrução seguinte.
    fn clear_prefixes(&mut self) {
        self.sfr &= !(flag::B | flag::ALT1 | flag::ALT2);
        self.source = 0;
        self.dest = 0;
    }

    fn jump(&mut self, target: u16) {
        self.r[15] = target;
        self.jumped = true;
    }

    // --- Execução ---------------------------------------------------------

    fn execute(&mut self, opcode: u8, memory: &mut Memory) {
        let n = usize::from(opcode & 0x0f);
        let (alt1, alt2) = (self.is(flag::ALT1), self.is(flag::ALT2));
        match opcode {
            // Desvios e prefixos não limpam os prefixos.
            0x05..=0x0f => return self.branch(opcode, memory),
            0x10..=0x1f if !self.is(flag::B) => {
                self.dest = n;
                return;
            }
            0x20..=0x2f => {
                self.source = n;
                self.dest = n;
                self.sfr |= flag::B;
                return;
            }
            0x3d..=0x3f => {
                self.sfr &= !flag::B;
                self.sfr |= [flag::ALT1, flag::ALT2, flag::ALT1 | flag::ALT2][n - 0xd];
                return;
            }
            0xb0..=0xbf if !self.is(flag::B) => {
                self.source = n;
                return;
            }

            // STOP
            0x00 => {
                if self.config & 0x80 == 0 {
                    self.sfr |= flag::IRQ;
                }
                self.sfr &= !flag::GO;
                self.pipeline = NOP;
            }
            0x01 => {} // NOP
            // CACHE
            0x02 => {
                let base = self.r[15] & 0xfff0;
                if self.cache_base != base {
                    self.cache_base = base;
                    self.cache_valid = 0;
                }
            }
            // LSR
            0x03 => {
                let value = self.sr();
                self.set_flag(flag::CY, value & 1 != 0);
                self.result(value >> 1, memory);
            }
            // ROL
            0x04 => {
                let (value, carry) = (self.sr(), u16::from(self.is(flag::CY)));
                self.set_flag(flag::CY, value & 0x8000 != 0);
                self.result(value << 1 | carry, memory);
            }
            // MOVE
            0x10..=0x1f => self.set_register(n, self.sr(), memory),
            // STW e STB
            0x30..=0x3b => {
                self.ram_addr = self.r[n];
                if alt1 {
                    self.write_ram(self.ram_addr, self.sr() as u8, memory);
                } else {
                    self.write_ram16(self.ram_addr, self.sr(), memory);
                }
            }
            // LOOP
            0x3c => {
                self.r[12] = self.r[12].wrapping_sub(1);
                self.set_zs(self.r[12]);
                if self.r[12] != 0 {
                    self.jump(self.r[13]);
                }
            }
            // LDW e LDB
            0x40..=0x4b => {
                self.ram_addr = self.r[n];
                let value = if alt1 {
                    u16::from(self.read_ram(self.ram_addr, memory))
                } else {
                    self.read_ram16(self.ram_addr, memory)
                };
                self.set_register(self.dest, value, memory);
            }
            // PLOT e RPIX
            0x4c => {
                let (x, y) = (self.r[1] as u8, self.r[2] as u8);
                if alt1 {
                    let pixel = self.read_pixel(x, y, memory);
                    self.result(u16::from(pixel), memory);
                } else {
                    self.plot(x, y, memory);
                    self.r[1] = self.r[1].wrapping_add(1);
                }
            }
            0x4d => self.result(self.sr().swap_bytes(), memory), // SWAP
            // COLOR e CMODE
            0x4e => {
                let value = self.sr() as u8;
                if alt1 {
                    self.plot_options = value & 0x1f;
                } else {
                    self.color = self.filter_color(value);
                }
            }
            0x4f => self.result(!self.sr(), memory), // NOT
            // ADD e ADC
            0x50..=0x5f => {
                let (a, b) = (self.sr(), if alt2 { n as u16 } else { self.r[n] });
                let carry = u32::from(alt1 && self.is(flag::CY));
                let sum = u32::from(a) + u32::from(b) + carry;
                let value = sum as u16;
                self.set_flag(flag::OV, !(a ^ b) & (b ^ value) & 0x8000 != 0);
                self.set_flag(flag::CY, sum > 0xffff);
                self.result(value, memory);
            }
            // SUB, SBC e CMP
            0x60..=0x6f => {
                let immediate = alt2 && !alt1;
                let (a, b) = (self.sr(), if immediate { n as u16 } else { self.r[n] });
                let borrow = i32::from(alt1 && !alt2 && !self.is(flag::CY));
                let difference = i32::from(a) - i32::from(b) - borrow;
                let value = difference as u16;
                self.set_flag(flag::OV, (a ^ b) & (a ^ value) & 0x8000 != 0);
                self.set_flag(flag::CY, difference >= 0);
                self.set_zs(value);
                if !(alt1 && alt2) {
                    self.set_register(self.dest, value, memory);
                }
            }
            // MERGE: aqui as flags testam grupos de bits.
            0x70 => {
                let value = self.r[7] & 0xff00 | self.r[8] >> 8;
                self.set_register(self.dest, value, memory);
                self.set_flag(flag::OV, value & 0xc0c0 != 0);
                self.set_flag(flag::S, value & 0x8080 != 0);
                self.set_flag(flag::CY, value & 0xe0e0 != 0);
                self.set_flag(flag::Z, value & 0xf0f0 != 0);
            }
            // AND e BIC
            0x71..=0x7f => {
                let b = if alt2 { n as u16 } else { self.r[n] };
                self.result(self.sr() & if alt1 { !b } else { b }, memory);
            }
            // MULT e UMULT
            0x80..=0x8f => {
                let b = if alt2 { n as u16 } else { self.r[n] };
                let value = if alt1 {
                    (self.sr() & 0xff) * (b & 0xff)
                } else {
                    (i16::from(self.sr() as i8) * i16::from(b as i8)) as u16
                };
                self.result(value, memory);
                if self.config & 0x20 == 0 {
                    self.step(self.cycle(), memory);
                }
            }
            0x90 => self.write_ram16(self.ram_addr, self.sr(), memory), // SBK
            0x91..=0x94 => self.r[11] = self.r[15].wrapping_add(n as u16), // LINK
            0x95 => self.result(self.sr() as i8 as u16, memory),        // SEX
            // ASR e DIV2
            0x96 => {
                let value = self.sr();
                self.set_flag(flag::CY, value & 1 != 0);
                // DIV2 arredonda -1 para 0.
                let shifted = if alt1 && value == 0xffff { 0 } else { (value as i16 >> 1) as u16 };
                self.result(shifted, memory);
            }
            // ROR
            0x97 => {
                let (value, carry) = (self.sr(), u16::from(self.is(flag::CY)));
                self.set_flag(flag::CY, value & 1 != 0);
                self.result(carry << 15 | value >> 1, memory);
            }
            // JMP e LJMP
            0x98..=0x9d => {
                if alt1 {
                    self.program_bank = self.r[n] as u8 & 0x7f;
                    self.jump(self.sr());
                    self.cache_base = self.r[15] & 0xfff0;
                    self.cache_valid = 0;
                } else {
                    self.jump(self.r[n]);
                }
            }
            0x9e => self.result8(self.sr() & 0xff, memory), // LOB
            // FMULT e LMULT
            0x9f => {
                let product = i32::from(self.sr() as i16) * i32::from(self.r[6] as i16);
                if alt1 {
                    self.r[4] = product as u16;
                }
                self.result((product >> 16) as u16, memory);
                self.set_flag(flag::CY, product & 0x8000 != 0);
                let cycles = if self.config & 0x20 != 0 { 3 } else { 7 };
                self.step(cycles * self.cycle(), memory);
            }
            // IBT, LMS e SMS
            0xa0..=0xaf => {
                let byte = self.operand(memory);
                if alt1 || alt2 {
                    self.ram_addr = u16::from(byte) << 1;
                }
                if alt1 {
                    let value = self.read_ram16(self.ram_addr, memory);
                    self.set_register(n, value, memory);
                } else if alt2 {
                    self.write_ram16(self.ram_addr, self.r[n], memory);
                } else {
                    self.set_register(n, byte as i8 as u16, memory);
                }
            }
            // MOVES
            0xb0..=0xbf => {
                let value = self.r[n];
                self.set_flag(flag::OV, value & 0x80 != 0);
                self.result(value, memory);
            }
            0xc0 => self.result8(self.sr() >> 8, memory), // HIB
            // OR e XOR
            0xc1..=0xcf => {
                let b = if alt2 { n as u16 } else { self.r[n] };
                self.result(if alt1 { self.sr() ^ b } else { self.sr() | b }, memory);
            }
            // INC
            0xd0..=0xde => {
                let value = self.r[n].wrapping_add(1);
                self.set_zs(value);
                self.set_register(n, value, memory);
            }
            // GETC, RAMB e ROMB
            0xdf => match (alt2, alt1) {
                (false, _) => {
                    let value = self.rom_buffer(memory);
                    self.color = self.filter_color(value);
                }
                (true, false) => {
                    self.finish_ram(memory);
                    self.ram_bank = self.sr() as u8 & 1;
                }
                (true, true) => {
                    self.finish_rom(memory);
                    self.rom_bank = self.sr() as u8 & 0x7f;
                }
            },
            // DEC
            0xe0..=0xee => {
                let value = self.r[n].wrapping_sub(1);
                self.set_zs(value);
                self.set_register(n, value, memory);
            }
            // GETB, GETBH, GETBL e GETBS
            0xef => {
                let byte = self.rom_buffer(memory);
                let value = match (alt2, alt1) {
                    (false, false) => u16::from(byte),
                    (false, true) => u16::from(byte) << 8 | self.sr() & 0xff,
                    (true, false) => self.sr() & 0xff00 | u16::from(byte),
                    (true, true) => byte as i8 as u16,
                };
                self.set_register(self.dest, value, memory);
            }
            // IWT, LM e SM
            0xf0..=0xff => {
                let word = self.operand16(memory);
                if alt1 {
                    self.ram_addr = word;
                    let value = self.read_ram16(word, memory);
                    self.set_register(n, value, memory);
                } else if alt2 {
                    self.ram_addr = word;
                    self.write_ram16(word, self.r[n], memory);
                } else {
                    self.set_register(n, word, memory);
                }
            }
        }
        self.clear_prefixes();
    }

    fn branch(&mut self, opcode: u8, memory: &mut Memory) {
        let offset = self.operand(memory) as i8;
        let less = self.is(flag::S) != self.is(flag::OV);
        let taken = match opcode {
            0x05 => true,
            0x06 => !less,
            0x07 => less,
            0x08 => !self.is(flag::Z),
            0x09 => self.is(flag::Z),
            0x0a => !self.is(flag::S),
            0x0b => self.is(flag::S),
            0x0c => !self.is(flag::CY),
            0x0d => self.is(flag::CY),
            0x0e => !self.is(flag::OV),
            _ => self.is(flag::OV),
        };
        if taken {
            self.jump(self.r[15].wrapping_add_signed(i16::from(offset)));
        }
    }

    // --- Desenho ----------------------------------------------------------

    /// Aplica as opções de `CMODE` a uma cor vinda de COLOR ou GETC.
    fn filter_color(&self, value: u8) -> u8 {
        if self.plot_options & por::HIGH_NIBBLE != 0 {
            self.color & 0xf0 | value >> 4
        } else if self.plot_options & por::FREEZE_HIGH != 0 {
            self.color & 0xf0 | value & 0x0f
        } else {
            value
        }
    }

    fn bits_per_pixel(&self) -> u16 {
        [2, 4, 4, 8][usize::from(self.screen_mode & 3)]
    }

    fn plot(&mut self, x: u8, y: u8, memory: &mut Memory) {
        let full_color = self.screen_mode & 3 == 3;
        let options = self.plot_options;
        let tested = if full_color && options & por::FREEZE_HIGH == 0 {
            self.color
        } else {
            self.color & 0x0f
        };
        if options & por::OPAQUE == 0 && tested == 0 {
            return;
        }
        let mut color = self.color;
        if options & por::DITHER != 0 && !full_color {
            if (x ^ y) & 1 != 0 {
                color >>= 4;
            }
            color &= 0x0f;
        }

        let position = u16::from(y) << 5 | u16::from(x >> 3);
        if position != self.rows[0].position {
            self.retire_row(memory);
            self.rows[0].position = position;
        }
        let bit = 7 - (x & 7);
        self.rows[0].pixels[usize::from(bit)] = color;
        self.rows[0].pending |= 1 << bit;
        if self.rows[0].pending == 0xff {
            self.retire_row(memory);
        }
    }

    /// Passa a linha atual para o segundo buffer, gravando o que estava nele.
    fn retire_row(&mut self, memory: &mut Memory) {
        self.flush_row(1, memory);
        self.rows[1] = self.rows[0];
        self.rows[0].pending = 0;
    }

    /// Endereço, no banco `$70`, da linha de tile que contém o ponto.
    fn tile_row_address(&self, x: u8, y: u8) -> usize {
        let (x, y) = (u32::from(x), u32::from(y));
        let height = if self.plot_options & por::OBJ != 0 {
            3
        } else {
            self.screen_mode >> 4 & 2 | self.screen_mode >> 2 & 1
        };
        let (column, row) = (x >> 3, y >> 3);
        let tile = match height {
            0 => column * 16 + row,
            1 => column * 20 + row,
            2 => column * 24 + row,
            _ => (y & 0x80) << 2 | (x & 0x80) << 1 | (row & 15) << 4 | column & 15,
        };
        let tile_size = u32::from(self.bits_per_pixel()) * 8;
        (tile * tile_size + (u32::from(self.screen_base) << 10) + (y & 7) * 2) as usize
    }

    fn flush_row(&mut self, index: usize, memory: &mut Memory) {
        let row = self.rows[index];
        if row.pending == 0 {
            return;
        }
        let base = self.tile_row_address((row.position << 3) as u8, (row.position >> 5) as u8);
        for plane in 0..self.bits_per_pixel() {
            let addr = (base + plane_offset(plane)) & (memory.ram.len() - 1);
            let mut data = 0;
            for (bit, pixel) in row.pixels.iter().enumerate() {
                data |= (pixel >> plane & 1) << bit;
            }
            // Linha incompleta: preserva os pixels que já estavam na RAM.
            if row.pending != 0xff {
                self.step(self.access(), memory);
                data = data & row.pending | memory.ram[addr] & !row.pending;
            }
            self.step(self.access(), memory);
            memory.ram[addr] = data;
        }
        self.rows[index].pending = 0;
    }

    /// RPIX: grava o que estiver pendente e lê um ponto de volta.
    fn read_pixel(&mut self, x: u8, y: u8, memory: &mut Memory) -> u8 {
        self.flush_row(1, memory);
        self.flush_row(0, memory);
        let base = self.tile_row_address(x, y);
        let bit = 7 - (x & 7);
        let mut pixel = 0;
        for plane in 0..self.bits_per_pixel() {
            self.step(self.access(), memory);
            let addr = (base + plane_offset(plane)) & (memory.ram.len() - 1);
            pixel |= (memory.ram[addr] >> bit & 1) << plane;
        }
        pixel
    }
}

/// Os planos vêm aos pares, com 16 bytes entre um par e outro.
fn plane_offset(plane: u16) -> usize {
    usize::from((plane >> 1) * 16 + (plane & 1))
}

state!(PixelRow { position, pixels, pending });
state!(SuperFx {
    r,
    sfr,
    program_bank,
    rom_bank,
    ram_bank,
    cache_base,
    cache,
    cache_valid,
    screen_base,
    screen_mode,
    color,
    plot_options,
    config,
    fast,
    source,
    dest,
    pipeline,
    jumped,
    ram_addr,
    rom_data,
    rom_wait,
    ram_wait,
    ram_write,
    rows,
    write_latch,
    clock
});
