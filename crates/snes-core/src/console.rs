use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::cartridge::Cartridge;
use crate::cpu::{Cpu, flag};
use crate::disasm::disassemble;
use crate::state::{self, State, StateError, state};
use crate::system::System;

/// O console completo. `clone` é um save state.
#[derive(Clone)]
pub struct Console {
    pub cpu: Cpu,
    pub system: System,
}

state!(Console { cpu, system });

impl Console {
    /// Insere o cartucho e liga.
    pub fn new(cart: Cartridge) -> Self {
        let mut console = Self { cpu: Cpu::new(), system: System::new(cart) };
        console.cpu.reset(&mut console.system);
        console
    }

    /// Executa uma instrução.
    pub fn step(&mut self) {
        self.cpu.step(&mut self.system);
    }

    /// Executa até a entrada do próximo vblank.
    pub fn run_frame(&mut self) {
        let frame = self.system.frame;
        while self.system.frame == frame {
            self.step();
        }
        self.system.sync_apu();
    }

    /// Linha de trace da próxima instrução: endereço, disassembly,
    /// registradores e posição do feixe.
    pub fn trace_line(&self) -> String {
        let c = &self.cpu;
        let mut bytes = [0; 4];
        for (i, byte) in bytes.iter_mut().enumerate() {
            let pc = c.pc.wrapping_add(i as u16);
            *byte = self.system.peek(u32::from(c.pbr) << 16 | u32::from(pc));
        }
        let (text, _) = disassemble(bytes, c.pc, c.p & flag::M != 0, c.p & flag::X != 0);
        let mut flags = String::new();
        for (i, name) in "nvmxdizc".chars().enumerate() {
            let on = c.p & 0x80 >> i != 0;
            flags.push(if on { name.to_ascii_uppercase() } else { name });
        }
        format!(
            "{:02X}{:04X}  {text:<16} A:{:04X} X:{:04X} Y:{:04X} S:{:04X} D:{:04X} DB:{:02X} P:{flags} {} V:{:<3} H:{}",
            c.pbr,
            c.pc,
            c.a,
            c.x,
            c.y,
            c.s,
            c.d,
            c.dbr,
            if c.e { 'E' } else { 'e' },
            self.system.line,
            self.system.dot()
        )
    }

    /// Tudo o que é preciso para voltar a este ponto, menos a ROM.
    pub fn save_state(&self) -> Vec<u8> {
        let mut out = state::header(self.system.cart.rom());
        self.save(&mut out);
        out
    }

    /// Volta a um ponto guardado. Em caso de erro, nada muda.
    pub fn load_state(&mut self, data: &[u8]) -> Result<(), StateError> {
        let mut data = state::check_header(data, self.system.cart.rom())?;
        let mut console = self.clone();
        console.load(&mut data).filter(|()| data.is_empty()).ok_or(StateError::Damaged)?;
        *self = console;
        Ok(())
    }
}
