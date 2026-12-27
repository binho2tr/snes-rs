//! CX4 da Capcom: um DSP Hitachi HG51B S169 de 24 bits a 20 MHz.
//!
//! O programa vem da própria ROM do jogo, em páginas de 256 instruções que ele
//! copia para um cache de duas páginas. As tabelas matemáticas internas são
//! calculadas aqui, então não é preciso nenhum arquivo do chip.
//!
//! O conjunto de instruções segue o documentado pelo projeto ares (licença ISC).

use crate::state::{state, state_enum};
use alloc::boxed::Box;
use alloc::vec;

const CLOCK: u64 = 20_000_000;
const MASK: u32 = 0xff_ffff;
const SIGN: u32 = 0x80_0000;

/// Registradores $50 a $5F: constantes prontas.
const CONSTANTS: [u32; 16] = [
    0x00_0000, 0xff_ffff, 0x00_ff00, 0xff_0000, 0x00_ffff, 0xff_ff00, 0x80_0000, 0x7f_ffff,
    0x00_8000, 0x00_7fff, 0xff_7fff, 0xff_ff7f, 0x01_0000, 0xfe_ffff, 0x00_0100, 0x00_feff,
];

#[derive(Clone, Default)]
struct Registers {
    /// Página e posição da próxima instrução.
    page: u16,
    pc: u8,
    n: bool,
    z: bool,
    c: bool,
    v: bool,
    a: u32,
    /// Página usada pelos saltos longos.
    p: u16,
    /// Produto de 48 bits.
    mul: u64,
    /// Dado e endereço do barramento externo.
    mdr: u32,
    mar: u32,
    rom: u32,
    ram: u32,
    dpr: u32,
    gpr: [u32; 16],
    stack: [u32; 8],
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Transfer {
    #[default]
    Read,
    Write,
}

/// Acesso ao barramento externo que corre em paralelo com o programa.
#[derive(Clone, Copy, Default)]
struct BusAccess {
    transfer: Transfer,
    addr: u32,
    pending: u32,
}

#[derive(Clone)]
struct Cache {
    page: usize,
    lock: [bool; 2],
    /// Endereço de cada página carregada.
    addr: [Option<u32>; 2],
    base: u32,
    /// Página e posição escritas pela CPU para iniciar o programa.
    start_page: u16,
    start_pc: u8,
}

#[derive(Clone)]
pub struct Cx4 {
    r: Registers,
    program: Box<[[u16; 256]; 2]>,
    data_rom: Box<[u32]>,
    data_ram: Box<[u8]>,
    cache: Cache,
    bus: Option<BusAccess>,

    halted: bool,
    /// Transferência inválida: só uma escrita em $7F53 destrava.
    locked: bool,
    /// Pausa pedida pela CPU; `Some(0)` não tem fim.
    suspend: Option<u32>,
    /// Um DMA ou uma carga de cache está ocupando o barramento.
    transferring: bool,

    irq_disabled: bool,
    irq_flag: bool,
    irq_line: bool,
    rom_select: u8,
    wait_rom: u32,
    wait_ram: u32,
    vectors: [u8; 32],
    dma_source: u32,
    dma_target: u32,
    dma_length: u32,

    /// Ciclos a executar; fica negativo enquanto uma operação longa termina.
    credit: i64,
    /// Fração de ciclo, em unidades de 1/frequência do console.
    fraction: u64,
    frequency: u64,
    clock: u64,
}

/// O que há em um endereço, visto tanto pela CPU quanto pelo CX4.
enum Place {
    Rom(usize),
    /// RAM externa: prevista no mapa, mas ausente nos cartuchos lançados.
    Ram,
    DataRam(usize),
    Register(u16),
    Nothing,
}

fn place(addr: u32) -> Place {
    if addr & 0x40_8000 == 0x8000 || addr >= 0xc0_0000 {
        Place::Rom(((addr & 0x3f_0000) >> 1 | addr & 0x7fff) as usize)
    } else if addr & 0xf8_8000 == 0x70_0000 {
        Place::Ram
    } else if addr & 0x40_e000 != 0x6000 {
        Place::Nothing
    } else if addr & 0xc00 == 0xc00 {
        Place::Register(0x7c00 | addr as u16 & 0x3ff)
    } else {
        Place::DataRam(addr as usize & 0xfff)
    }
}

/// Troca o byte `index` de um valor.
fn set_byte(value: &mut u32, index: u32, byte: u8) {
    let shift = index * 8;
    *value = *value & !(0xff << shift) | u32::from(byte) << shift;
}

fn sign_extend(value: u32) -> i64 {
    i64::from((value << 8) as i32 >> 8)
}

impl Cx4 {
    /// `frequency` é o clock do console, para medir o tempo do chip.
    pub fn new(frequency: u64) -> Self {
        Self {
            r: Registers::default(),
            program: Box::new([[0; 256]; 2]),
            data_rom: math_tables(),
            data_ram: vec![0; 0xc00].into_boxed_slice(),
            cache: Cache {
                page: 0,
                lock: [false; 2],
                addr: [None; 2],
                base: 0,
                start_page: 0,
                start_pc: 0,
            },
            bus: None,
            halted: true,
            locked: false,
            suspend: None,
            transferring: false,
            irq_disabled: false,
            irq_flag: false,
            irq_line: false,
            rom_select: 1,
            wait_rom: 3,
            wait_ram: 3,
            vectors: [0; 32],
            dma_source: 0,
            dma_target: 0,
            dma_length: 0,
            credit: 0,
            fraction: 0,
            frequency,
            clock: 0,
        }
    }

    pub fn irq(&self) -> bool {
        self.irq_line
    }

    /// O chip está usando a ROM?
    fn busy(&self) -> bool {
        self.transferring || self.bus.is_some()
    }

    // --- Lado da CPU ------------------------------------------------------

    pub fn read(&self, addr: u32, rom: &[u8]) -> Option<u8> {
        match place(addr) {
            Place::Rom(index) if !self.busy() => Some(rom[index & (rom.len() - 1)]),
            // Com a ROM ocupada, a CPU só enxerga os vetores substitutos.
            Place::Rom(_) if addr & 0x7f_ffc0 == 0xffc0 => {
                Some(self.read_register(0x7f40 | addr as u16 & 0x3f))
            }
            Place::Rom(_) | Place::Nothing => None,
            _ => Some(self.fetch(addr, rom)),
        }
    }

    pub fn write(&mut self, addr: u32, value: u8, rom: &[u8]) {
        match place(addr) {
            Place::DataRam(index) => self.data_ram[index_ram(index)] = value,
            Place::Register(register) => self.write_register(register, value, rom),
            _ => {}
        }
    }

    fn read_register(&self, register: u16) -> u8 {
        let byte = |value: u32, first: u16| (value >> ((register - first) * 8)) as u8;
        match register {
            0x7f40..=0x7f42 => byte(self.dma_source, 0x7f40),
            0x7f43..=0x7f44 => byte(self.dma_length, 0x7f43),
            0x7f45..=0x7f47 => byte(self.dma_target, 0x7f45),
            0x7f48 => self.cache.page as u8,
            0x7f49..=0x7f4b => byte(self.cache.base, 0x7f49),
            0x7f4c => u8::from(self.cache.lock[0]) | u8::from(self.cache.lock[1]) << 1,
            0x7f4d..=0x7f4e => byte(self.cache.start_page.into(), 0x7f4d),
            0x7f4f => self.cache.start_pc,
            0x7f50 => (self.wait_ram | self.wait_rom << 4) as u8,
            0x7f51 => u8::from(self.irq_disabled),
            0x7f52 => self.rom_select,
            0x7f53..=0x7f57 | 0x7f59 | 0x7f5b..=0x7f5f => {
                let busy = self.busy();
                u8::from(self.suspend.is_some())
                    | u8::from(self.irq_flag) << 1
                    | u8::from(busy || !self.halted) << 6
                    | u8::from(busy) << 7
            }
            0x7f60..=0x7f7f => self.vectors[usize::from(register & 0x1f)],
            0x7f80..=0x7faf | 0x7fc0..=0x7fef => {
                let index = register & 0x3f;
                (self.r.gpr[usize::from(index / 3)] >> (index % 3 * 8)) as u8
            }
            _ => 0,
        }
    }

    fn write_register(&mut self, register: u16, value: u8, rom: &[u8]) {
        let index = |first: u16| u32::from(register - first);
        match register {
            0x7f40..=0x7f42 => set_byte(&mut self.dma_source, index(0x7f40), value),
            0x7f43..=0x7f44 => set_byte(&mut self.dma_length, index(0x7f43), value),
            0x7f45..=0x7f47 => {
                set_byte(&mut self.dma_target, index(0x7f45), value);
                if register == 0x7f47 && self.halted {
                    self.dma(rom);
                }
            }
            0x7f48 => {
                self.cache.page = usize::from(value & 1);
                if self.halted {
                    self.r.page = self.cache.start_page;
                    self.load_page(rom);
                }
            }
            0x7f49..=0x7f4b => set_byte(&mut self.cache.base, index(0x7f49), value),
            0x7f4c => self.cache.lock = [value & 1 != 0, value & 2 != 0],
            0x7f4d => self.cache.start_page = self.cache.start_page & 0x7f00 | u16::from(value),
            0x7f4e => {
                self.cache.start_page = self.cache.start_page & 0xff | u16::from(value & 0x7f) << 8;
            }
            0x7f4f => {
                self.cache.start_pc = value;
                if self.halted {
                    self.halted = false;
                    self.r.page = self.cache.start_page;
                    self.r.pc = value;
                }
            }
            0x7f50 => {
                self.wait_ram = u32::from(value & 7);
                self.wait_rom = u32::from(value >> 4 & 7);
            }
            0x7f51 => {
                self.irq_disabled = value & 1 != 0;
                if self.irq_disabled {
                    self.irq_flag = false;
                    self.irq_line = false;
                }
            }
            0x7f52 => self.rom_select = value & 1,
            0x7f53 => {
                self.locked = false;
                self.halted = true;
            }
            // $7F55 para sem prazo; os seguintes, por múltiplos de 32 ciclos.
            0x7f55..=0x7f5c => self.suspend = Some(index(0x7f55) * 32),
            0x7f5d => self.suspend = None,
            0x7f5e => self.irq_flag = false,
            0x7f60..=0x7f7f => self.vectors[usize::from(register & 0x1f)] = value,
            0x7f80..=0x7faf | 0x7fc0..=0x7fef => {
                let index = register & 0x3f;
                set_byte(&mut self.r.gpr[usize::from(index / 3)], u32::from(index % 3), value);
            }
            _ => {}
        }
    }

    // --- Tempo ------------------------------------------------------------

    pub fn run_until(&mut self, clock: u64, rom: &[u8]) {
        let elapsed = clock - self.clock;
        self.clock = clock;
        // Parado, não há o que contar.
        if self.halted && !self.transferring && self.bus.is_none() && self.suspend.is_none() {
            return;
        }
        self.fraction += elapsed * CLOCK;
        self.credit += (self.fraction / self.frequency) as i64;
        self.fraction %= self.frequency;
        while self.credit > 0 {
            self.transferring = false;
            match self.suspend {
                _ if self.locked => return self.credit = 0,
                Some(0) => return self.credit = 0,
                Some(cycles) => {
                    self.suspend = None;
                    self.tick(cycles, rom);
                }
                None if self.halted && self.bus.is_none() => return self.credit = 0,
                None if self.halted => self.tick(1, rom),
                None => self.execute(rom),
            }
        }
    }

    /// Gasta ciclos e conclui o acesso externo que vencer nesse tempo.
    fn tick(&mut self, cycles: u32, rom: &[u8]) {
        self.credit -= i64::from(cycles);
        let Some(access) = &mut self.bus else { return };
        if access.pending > cycles {
            access.pending -= cycles;
            return;
        }
        let access = *access;
        self.bus = None;
        match access.transfer {
            Transfer::Read => self.r.mdr = self.fetch(access.addr, rom).into(),
            Transfer::Write => self.write(access.addr, self.r.mdr as u8, rom),
        }
    }

    /// Leitura feita pelo próprio chip.
    fn fetch(&self, addr: u32, rom: &[u8]) -> u8 {
        match place(addr) {
            Place::Rom(index) => rom[index & (rom.len() - 1)],
            Place::DataRam(index) => self.data_ram[index_ram(index)],
            Place::Register(register) => self.read_register(register),
            Place::Ram | Place::Nothing => 0,
        }
    }

    /// Ciclos de um acesso.
    fn access_time(&self, addr: u32) -> u32 {
        match place(addr) {
            Place::Rom(_) => 1 + self.wait_rom,
            Place::Ram => 1 + self.wait_ram,
            _ => 0,
        }
    }

    fn dma(&mut self, rom: &[u8]) {
        for offset in 0..self.dma_length {
            let source = (self.dma_source + offset) & MASK;
            let target = (self.dma_target + offset) & MASK;
            if matches!(
                (place(source), place(target)),
                (Place::Rom(_), Place::Rom(_)) | (Place::Ram, Place::Ram)
            ) {
                self.locked = true;
                return;
            }
            self.credit -= i64::from(self.access_time(source) + self.access_time(target));
            let value = self.fetch(source, rom);
            // Escrever no registrador que dispara o DMA não o reinicia.
            if let Place::DataRam(index) = place(target) {
                self.data_ram[index_ram(index)] = value;
            }
        }
        self.transferring = true;
    }

    // --- Cache de programa ------------------------------------------------

    fn page_addr(&self) -> u32 {
        (self.cache.base + u32::from(self.r.page) * 512) & MASK
    }

    /// Garante a página atual no cache; `false` se as duas estão travadas.
    fn select_page(&mut self, rom: &[u8]) -> bool {
        let addr = Some(self.page_addr());
        if self.cache.addr[self.cache.page] == addr {
            return true;
        }
        self.cache.page ^= 1;
        if self.cache.addr[self.cache.page] == addr {
            return true;
        }
        if self.cache.lock[self.cache.page] {
            self.cache.page ^= 1;
            if self.cache.lock[self.cache.page] {
                return false;
            }
        }
        self.load_page(rom);
        true
    }

    fn load_page(&mut self, rom: &[u8]) {
        let addr = self.page_addr();
        self.cache.addr[self.cache.page] = Some(addr);
        for i in 0..256 {
            let word = (addr + i * 2) & MASK;
            let bytes = [self.fetch(word, rom), self.fetch((word + 1) & MASK, rom)];
            self.program[self.cache.page][i as usize] = u16::from_le_bytes(bytes);
        }
        self.credit -= i64::from(512 * self.access_time(addr));
        self.transferring = true;
    }

    fn halt(&mut self) {
        self.halted = true;
        if !self.irq_disabled {
            self.irq_flag = true;
            self.irq_line = true;
        }
    }

    /// Passa à próxima instrução. No fim da página 0 continua na página 1.
    fn advance(&mut self, rom: &[u8]) {
        self.r.pc = self.r.pc.wrapping_add(1);
        if self.r.pc != 0 {
            return;
        }
        if self.cache.page == 1 {
            return self.halt();
        }
        self.cache.page = 1;
        if self.cache.lock[1] {
            return self.halt();
        }
        self.r.page = self.r.p;
        if !self.select_page(rom) {
            self.halt();
        }
    }

    // --- Instruções -------------------------------------------------------

    fn execute(&mut self, rom: &[u8]) {
        if !self.select_page(rom) {
            return self.halt();
        }
        let opcode = self.program[self.cache.page][usize::from(self.r.pc)];
        self.advance(rom);
        self.tick(1, rom);

        let imm = u32::from(opcode & 0xff);
        // Bit 10: o operando é imediato em vez de registrador.
        let immediate = opcode & 0x400 != 0;
        // Deslocamento do acumulador nas operações lógicas e aritméticas.
        let shift = [0, 1, 8, 16][usize::from(opcode >> 8 & 3)];
        match opcode >> 10 {
            0x02..=0x06 | 0x0a..=0x0e => self.branch(opcode, rom),
            0x07 => {
                if let Some(access) = self.bus {
                    self.tick(access.pending, rom);
                }
            }
            0x09 => {
                let flag = [self.r.v, self.r.c, self.r.z, self.r.n][usize::from(opcode >> 8 & 3)];
                if flag == (opcode & 1 != 0) {
                    self.advance(rom);
                    self.tick(1, rom);
                }
            }
            0x0f => {
                let target = self.r.stack[0];
                self.r.stack.copy_within(1.., 0);
                self.r.stack[7] = 0;
                self.r.page = (target >> 8) as u16;
                self.r.pc = target as u8;
                self.tick(2, rom);
            }
            0x10 => self.r.mar = (self.r.mar + 1) & MASK,
            0x12..=0x15 | 0x20..=0x25 | 0x28..=0x2f => {
                let a = self.r.a << shift & MASK;
                let operand = if immediate { imm } else { self.read_operand(opcode) };
                self.arithmetic(opcode >> 11, a, operand);
            }
            0x16 => match opcode >> 8 & 3 {
                1 => self.r.a = self.flags(self.r.a as u8 as i8 as u32),
                2 => self.r.a = self.flags(self.r.a as u16 as i16 as u32),
                _ => {}
            },
            0x18 | 0x19 => {
                let value = match (opcode >> 8 & 3, immediate) {
                    (_, true) => imm,
                    (3, false) => self.r.gpr[usize::from(opcode & 0xf)],
                    _ => self.read_operand(opcode),
                };
                match opcode >> 8 & 3 {
                    0 => self.r.a = value,
                    1 => self.r.mdr = value,
                    2 => self.r.mar = value,
                    _ => self.r.p = value as u16 & 0x7fff,
                }
            }
            0x1a | 0x1b => {
                let byte = u32::from(opcode >> 8 & 3);
                if byte < 3 {
                    let value = self.data_ram[self.data_index(immediate, imm)];
                    set_byte(&mut self.r.ram, byte, value);
                }
            }
            0x1c => self.r.rom = self.data_rom[self.r.a as usize & 0x3ff],
            0x1d => self.r.rom = self.data_rom[usize::from(opcode & 0x3ff)],
            0x1f => match opcode >> 8 & 3 {
                0 => self.r.p = self.r.p & 0x7f00 | imm as u16,
                1 => self.r.p = self.r.p & 0xff | (imm as u16 & 0x7f) << 8,
                _ => {}
            },
            0x26 | 0x27 => {
                let operand = if immediate { imm } else { self.read_operand(opcode) };
                let product = sign_extend(self.r.a) * sign_extend(operand);
                self.r.mul = product as u64 & 0xffff_ffff_ffff;
            }
            0x30..=0x37 => {
                let amount = if immediate { imm } else { self.read_operand(opcode) } & 0x1f;
                let amount = if amount > 24 { 0 } else { amount };
                let a = self.r.a;
                self.r.a = self.flags(match opcode >> 11 & 3 {
                    0 => a >> amount,
                    1 => (sign_extend(a) >> amount) as u32,
                    2 => a >> amount | a << (24 - amount),
                    _ => a << amount,
                });
            }
            0x38 => {
                let value = if opcode & 0x100 == 0 { self.r.a } else { self.r.mdr };
                if opcode & 0x200 == 0 {
                    self.write_operand(opcode, value);
                }
            }
            0x3a | 0x3b => {
                let byte = opcode >> 8 & 3;
                if byte < 3 {
                    let index = self.data_index(immediate, imm);
                    self.data_ram[index] = (self.r.ram >> (byte * 8)) as u8;
                }
            }
            0x3c => {
                core::mem::swap(&mut self.r.a, &mut self.r.gpr[usize::from(opcode & 0xf)]);
            }
            0x3e => {
                self.r.a = 0;
                self.r.p = 0;
                self.r.ram = 0;
                self.r.dpr = 0;
            }
            0x3f => self.halt(),
            _ => {} // NOP
        }
    }

    /// JMP e JSR, com ou sem condição.
    fn branch(&mut self, opcode: u16, rom: &[u8]) {
        let taken = match opcode >> 10 & 7 {
            2 => true,
            3 => self.r.z,
            4 => self.r.c,
            5 => self.r.n,
            _ => self.r.v,
        };
        if !taken {
            return;
        }
        if opcode & 0x2000 != 0 {
            self.r.stack.copy_within(..7, 1);
            self.r.stack[0] = u32::from(self.r.page) << 8 | u32::from(self.r.pc);
        }
        if opcode & 0x200 != 0 {
            self.r.page = self.r.p;
        }
        self.r.pc = opcode as u8;
        self.tick(2, rom);
    }

    fn arithmetic(&mut self, operation: u16, a: u32, operand: u32) {
        match operation {
            0x09 => _ = self.subtract(operand, a),
            0x0a => _ = self.subtract(a, operand),
            0x10 => {
                let sum = a + operand;
                self.r.c = sum > MASK;
                self.r.v = !(a ^ operand) & (a ^ sum) & SIGN != 0;
                self.r.a = self.flags(sum);
            }
            0x11 => self.r.a = self.subtract(operand, a),
            0x12 => self.r.a = self.subtract(a, operand),
            0x14 => self.r.a = self.flags(!a ^ operand),
            0x15 => self.r.a = self.flags(a ^ operand),
            0x16 => self.r.a = self.flags(a & operand),
            _ => self.r.a = self.flags(a | operand),
        }
    }

    fn subtract(&mut self, a: u32, b: u32) -> u32 {
        let difference = a.wrapping_sub(b);
        self.r.c = a >= b;
        self.r.v = !(a ^ b) & (a ^ difference) & SIGN != 0;
        self.flags(difference)
    }

    /// Corta em 24 bits e atualiza N e Z.
    fn flags(&mut self, value: u32) -> u32 {
        let value = value & MASK;
        self.r.n = value & SIGN != 0;
        self.r.z = value == 0;
        value
    }

    /// Posição na RAM de dados: pelo acumulador ou por DPR + imediato.
    fn data_index(&self, immediate: bool, imm: u32) -> usize {
        let addr = if immediate { self.r.dpr + imm } else { self.r.a };
        index_ram(addr as usize & 0xfff)
    }

    fn start_access(&mut self, transfer: Transfer, pending: u32) {
        self.bus = Some(BusAccess { transfer, addr: self.r.mar, pending });
    }

    fn read_operand(&mut self, opcode: u16) -> u32 {
        let register = opcode & 0x7f;
        match register {
            0x01 => (self.r.mul >> 24) as u32,
            0x02 => self.r.mul as u32 & MASK,
            0x03 => self.r.mdr,
            0x08 => self.r.rom,
            0x0c => self.r.ram,
            0x13 => self.r.mar,
            0x1c => self.r.dpr,
            0x20 => self.r.pc.into(),
            0x28 => self.r.p.into(),
            0x2e => {
                self.start_access(Transfer::Read, self.wait_rom);
                0
            }
            0x2f => {
                self.start_access(Transfer::Read, self.wait_ram);
                0
            }
            0x50..=0x5f => CONSTANTS[usize::from(register & 0xf)],
            0x60..=0x7f => self.r.gpr[usize::from(register & 0xf)],
            _ => 0,
        }
    }

    fn write_operand(&mut self, opcode: u16, value: u32) {
        let register = opcode & 0x7f;
        match register {
            0x01 => self.r.mul = self.r.mul & 0xff_ffff | u64::from(value) << 24,
            0x02 => self.r.mul = self.r.mul & !0xff_ffff | u64::from(value),
            0x03 => self.r.mdr = value,
            0x08 => self.r.rom = value,
            0x0c => self.r.ram = value,
            0x13 => self.r.mar = value,
            0x1c => self.r.dpr = value,
            0x20 => self.r.pc = value as u8,
            0x28 => self.r.p = value as u16 & 0x7fff,
            0x2e => self.start_access(Transfer::Write, self.wait_rom),
            0x2f => self.start_access(Transfer::Write, self.wait_ram),
            0x60..=0x7f => self.r.gpr[usize::from(register & 0xf)] = value,
            _ => {}
        }
    }
}

/// Os 3 KB de RAM se repetem parcialmente no espaço de 4 KB.
fn index_ram(index: usize) -> usize {
    if index >= 0xc00 { index - 0x400 } else { index }
}

/// ROM interna de 1024 valores: inverso, raiz e trigonometria do 1º quadrante,
/// sempre arredondados para baixo e limitados a 24 bits.
fn math_tables() -> Box<[u32]> {
    let angle = |i: u32| f64::from(i) * core::f64::consts::FRAC_PI_2 / 128.0;
    let entry = |index: u32| {
        let i = index & 0x7f;
        let value = match index {
            0x000 => u64::from(MASK),
            0x001..=0x0ff => u64::from(SIGN / index),
            0x100..=0x1ff => (u64::from(index & 0xff) << 40).isqrt(),
            0x200..=0x27f => (sine(angle(i)) * 16_777_216.0) as u64,
            0x280..=0x2ff => {
                (arcsine(f64::from(i) / 128.0) / core::f64::consts::FRAC_PI_2 * 8_388_608.0) as u64
            }
            0x300..=0x37f => (sine(angle(i)) / sine(angle(128 - i)) * 65_536.0) as u64,
            _ => (sine(angle(128 - i)) * 16_777_216.0) as u64,
        };
        value.min(MASK.into()) as u32
    };
    (0..0x400).map(entry).collect()
}

/// Seno entre 0 e 90 graus pela série de Taylor (a `core` não traz um).
fn sine(x: f64) -> f64 {
    let (mut term, mut sum) = (x, x);
    for i in 1..12 {
        term *= -x * x / f64::from(2 * i * (2 * i + 1));
        sum += term;
    }
    sum
}

/// Inverte `sine` pelo método de Newton.
fn arcsine(x: f64) -> f64 {
    let mut angle = x;
    for _ in 0..12 {
        angle -= (sine(angle) - x) / sine(core::f64::consts::FRAC_PI_2 - angle);
    }
    angle
}

state!(Registers { page, pc, n, z, c, v, a, p, mul, mdr, mar, rom, ram, dpr, gpr, stack });
state!(BusAccess { transfer, addr, pending });
state!(Cache { page, lock, addr, base, start_page, start_pc });
state!(Cx4 { r, program, data_ram, cache, bus, halted, locked, suspend, transferring, irq_disabled, irq_flag, irq_line, rom_select, wait_rom, wait_ram, vectors, dma_source, dma_target, dma_length, credit, fraction, clock } skip { data_rom, frequency });
state_enum!(Transfer { Read, Write });

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabelas_batem_com_as_documentadas() {
        let table = math_tables();
        // Primeiro e último valor de cada tabela, segundo o fullsnes.
        let ends = [
            (0x000, 0xff_ffff, 0x00_8080),
            (0x100, 0x00_0000, 0xff_7fdf),
            (0x200, 0x00_0000, 0xff_fb10),
            (0x280, 0x00_0000, 0x75_ceb4),
            (0x380, 0xff_ffff, 0x03_243a),
        ];
        for (start, first, last) in ends {
            let size = if start < 0x200 { 0x100 } else { 0x80 };
            assert_eq!((table[start], table[start + size - 1]), (first, last), "{start:03x}");
        }
        assert_eq!((table[0x200 + 64], table[0x300 + 64]), (0xb5_04f3, 0x01_0000));
    }
}
