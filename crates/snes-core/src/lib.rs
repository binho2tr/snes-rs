//! Núcleo do emulador de Super Nintendo.
//!
//! Sem dependências, sem estado global e sem `unsafe`: todo o estado fica em
//! structs, o que mantém save state, rewind e run-ahead triviais.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod apu;
pub mod cartridge;
mod console;
pub mod cpu;
mod cx4;
pub mod disasm;
mod dma;
mod dsp1;
mod dsp4;
pub mod io;
pub mod ppu;
mod sa1;
mod state;
mod superfx;
mod system;

pub use cartridge::{Cartridge, Region};
pub use console::Console;
pub use cpu::{Bus, Cpu};
pub use state::StateError;
pub use system::System;
