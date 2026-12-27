//! Estado do console em bytes, para guardar em disco e restaurar depois.
//!
//! A ROM não vai junto: só um resumo dela, para não restaurar em outro jogo.
//! Mudou algum campo salvo? Aumente `VERSION`.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::fmt;

const MAGIC: [u8; 4] = *b"SNRS";
const VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateError {
    /// Não é um estado do snes-rs.
    Unknown,
    /// De uma versão do emulador com outro formato.
    Version,
    /// De outra ROM.
    OtherGame,
    /// Incompleto ou com sobra.
    Damaged,
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unknown => "o arquivo não é um estado do snes-rs",
            Self::Version => "o estado é de outra versão do emulador",
            Self::OtherGame => "o estado é de outra ROM",
            Self::Damaged => "o estado está danificado",
        })
    }
}

impl core::error::Error for StateError {}

/// Começo do arquivo: identificação, formato e ROM.
pub(crate) fn header(rom: &[u8]) -> Vec<u8> {
    // FNV-1a de 64 bits.
    let digest = rom.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    });
    let mut out = MAGIC.to_vec();
    out.extend(VERSION.to_le_bytes());
    out.extend(digest.to_le_bytes());
    out
}

/// Confere o começo e devolve o resto.
pub(crate) fn check_header<'a>(data: &'a [u8], rom: &[u8]) -> Result<&'a [u8], StateError> {
    let expected = header(rom);
    if data.len() < expected.len() || data[..4] != MAGIC {
        return Err(StateError::Unknown);
    }
    if data[4..6] != expected[4..6] {
        return Err(StateError::Version);
    }
    data.strip_prefix(&expected[..]).ok_or(StateError::OtherGame)
}

pub(crate) trait State {
    fn save(&self, out: &mut Vec<u8>);
    /// Lê no lugar, avançando `input`. `None` se os dados não servirem.
    fn load(&mut self, input: &mut &[u8]) -> Option<()>;
}

/// Grava os campos na ordem dada. Um campo esquecido não compila.
macro_rules! state {
    ($type:ty { $($field:ident),* $(,)? } $(skip { $($skipped:ident),* })?) => {
        impl $crate::state::State for $type {
            fn save(&self, out: &mut alloc::vec::Vec<u8>) {
                let Self { $($field,)* $($($skipped: _,)*)? } = self;
                $($crate::state::State::save($field, out);)*
            }

            fn load(&mut self, input: &mut &[u8]) -> Option<()> {
                let Self { $($field,)* $($($skipped: _,)*)? } = self;
                $($crate::state::State::load($field, input)?;)*
                Some(())
            }
        }
    };
}

/// Enumerações sem dados, pela posição na lista.
macro_rules! state_enum {
    ($type:ident { $($variant:ident),* $(,)? }) => {
        impl $crate::state::State for $type {
            fn save(&self, out: &mut alloc::vec::Vec<u8>) {
                let all = [$($type::$variant),*];
                out.push(all.iter().position(|v| v == self).unwrap_or(0) as u8);
            }

            fn load(&mut self, input: &mut &[u8]) -> Option<()> {
                let mut index = 0_u8;
                $crate::state::State::load(&mut index, input)?;
                *self = *[$($type::$variant),*].get(usize::from(index))?;
                Some(())
            }
        }
    };
}

pub(crate) use {state, state_enum};

macro_rules! numbers {
    ($($type:ty)*) => {$(
        impl State for $type {
            fn save(&self, out: &mut Vec<u8>) {
                out.extend(self.to_le_bytes());
            }

            fn load(&mut self, input: &mut &[u8]) -> Option<()> {
                let (bytes, rest) = input.split_first_chunk()?;
                *self = Self::from_le_bytes(*bytes);
                *input = rest;
                Some(())
            }
        }
    )*};
}
numbers!(u8 u16 u32 u64 i16 i32 i64);

impl State for usize {
    fn save(&self, out: &mut Vec<u8>) {
        (*self as u64).save(out);
    }

    fn load(&mut self, input: &mut &[u8]) -> Option<()> {
        let mut value = 0_u64;
        value.load(input)?;
        *self = value.try_into().ok()?;
        Some(())
    }
}

impl State for bool {
    fn save(&self, out: &mut Vec<u8>) {
        out.push(u8::from(*self));
    }

    fn load(&mut self, input: &mut &[u8]) -> Option<()> {
        let mut value = 0_u8;
        value.load(input)?;
        *self = value != 0;
        Some(())
    }
}

/// Tamanho fixo: o de quem já está na memória.
impl<T: State> State for [T] {
    fn save(&self, out: &mut Vec<u8>) {
        self.iter().for_each(|item| item.save(out));
    }

    fn load(&mut self, input: &mut &[u8]) -> Option<()> {
        self.iter_mut().try_for_each(|item| item.load(input))
    }
}

impl<T: State, const N: usize> State for [T; N] {
    fn save(&self, out: &mut Vec<u8>) {
        self.as_slice().save(out);
    }

    fn load(&mut self, input: &mut &[u8]) -> Option<()> {
        self.as_mut_slice().load(input)
    }
}

impl<T: State + ?Sized> State for Box<T> {
    fn save(&self, out: &mut Vec<u8>) {
        (**self).save(out);
    }

    fn load(&mut self, input: &mut &[u8]) -> Option<()> {
        (**self).load(input)
    }
}

impl<T: State + Default> State for Option<T> {
    fn save(&self, out: &mut Vec<u8>) {
        self.is_some().save(out);
        if let Some(value) = self {
            value.save(out);
        }
    }

    fn load(&mut self, input: &mut &[u8]) -> Option<()> {
        let mut some = false;
        some.load(input)?;
        *self = if some {
            let mut value = T::default();
            value.load(input)?;
            Some(value)
        } else {
            None
        };
        Some(())
    }
}

impl<T: State + Default> State for VecDeque<T> {
    fn save(&self, out: &mut Vec<u8>) {
        self.len().save(out);
        self.iter().for_each(|item| item.save(out));
    }

    fn load(&mut self, input: &mut &[u8]) -> Option<()> {
        let mut length = 0_usize;
        length.load(input)?;
        self.clear();
        for _ in 0..length {
            let mut item = T::default();
            item.load(input)?;
            self.push_back(item);
        }
        Some(())
    }
}

impl<T: State + Default> State for Vec<T> {
    fn save(&self, out: &mut Vec<u8>) {
        self.len().save(out);
        self.as_slice().save(out);
    }

    fn load(&mut self, input: &mut &[u8]) -> Option<()> {
        let mut items = VecDeque::new();
        items.load(input)?;
        *self = items.into();
        Some(())
    }
}

macro_rules! tuples {
    ($(($($name:ident $index:tt),*))*) => {$(
        impl<$($name: State),*> State for ($($name,)*) {
            fn save(&self, out: &mut Vec<u8>) {
                $(self.$index.save(out);)*
            }

            fn load(&mut self, input: &mut &[u8]) -> Option<()> {
                $(self.$index.load(input)?;)*
                Some(())
            }
        }
    )*};
}
tuples!((A 0, B 1) (A 0, B 1, C 2));
