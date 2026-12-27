//! Filtros de imagem: os prontos e o que cada um ajusta. Quem desenha é
//! `ui/picture.rs`.

use serde::{Deserialize, Serialize};

/// Ligação entre o console e a TV.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Signal {
    Rgb,
    SVideo,
    Composite,
    Antenna,
}

/// Como os pontos são ampliados.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Pixels {
    Sharp,
    Even,
    Smooth,
    Scale2x,
    Xbr,
}

/// A trama da tela.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Mask {
    None,
    Aperture,
    Slot,
    Dots,
    Lcd,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub signal: Signal,
    pub pixels: Pixels,
    pub mask: Mask,
    /// Força da máscara; como as quatro seguintes, de 0 a 1.
    pub depth: f32,
    pub scanlines: f32,
    pub curve: f32,
    pub glow: f32,
    /// Mistura com o quadro anterior.
    pub blend: f32,
    /// De 0 a 2, em que 1 é neutro, como os dois seguintes.
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
}

const PLAIN: Look = Look {
    signal: Signal::Rgb,
    pixels: Pixels::Sharp,
    mask: Mask::None,
    depth: 0.5,
    scanlines: 0.0,
    curve: 0.0,
    glow: 0.0,
    blend: 0.0,
    brightness: 1.0,
    contrast: 1.0,
    saturation: 1.0,
};

impl Default for Look {
    fn default() -> Self {
        PLAIN
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Filter {
    None,
    Even,
    Smooth,
    Scale2x,
    Xbr,
    Scanlines,
    Television,
    Trinitron,
    Monitor,
    Composite,
    Antenna,
    Handheld,
    /// Os ajustes da pessoa.
    Custom,
}

impl Filter {
    pub const ALL: [(Self, &str); 13] = [
        (Self::None, "Nenhum"),
        (Self::Even, "Pixels uniformes"),
        (Self::Smooth, "Suave (bilinear)"),
        (Self::Scale2x, "Scale2x"),
        (Self::Xbr, "xBR"),
        (Self::Scanlines, "Linhas de varredura"),
        (Self::Television, "TV de tubo"),
        (Self::Trinitron, "Trinitron"),
        (Self::Monitor, "Monitor profissional"),
        (Self::Composite, "Vídeo composto (NTSC)"),
        (Self::Antenna, "TV antiga, pela antena"),
        (Self::Handheld, "Portátil (LCD)"),
        (Self::Custom, "Personalizado"),
    ];

    /// Os ajustes de um filtro pronto. `None` para o personalizado.
    pub fn look(self) -> Option<Look> {
        Some(match self {
            Self::None => PLAIN,
            Self::Even => Look { pixels: Pixels::Even, ..PLAIN },
            Self::Smooth => Look { pixels: Pixels::Smooth, ..PLAIN },
            Self::Scale2x => Look { pixels: Pixels::Scale2x, ..PLAIN },
            Self::Xbr => Look { pixels: Pixels::Xbr, ..PLAIN },
            Self::Scanlines => Look { pixels: Pixels::Even, scanlines: 0.6, ..PLAIN },
            Self::Television => Look {
                signal: Signal::Composite,
                pixels: Pixels::Smooth,
                mask: Mask::Slot,
                depth: 0.35,
                scanlines: 0.55,
                curve: 0.6,
                glow: 0.4,
                saturation: 1.1,
                ..PLAIN
            },
            Self::Trinitron => Look {
                signal: Signal::SVideo,
                pixels: Pixels::Smooth,
                mask: Mask::Aperture,
                depth: 0.35,
                scanlines: 0.65,
                curve: 0.2,
                glow: 0.3,
                saturation: 1.1,
                ..PLAIN
            },
            Self::Monitor => Look {
                pixels: Pixels::Even,
                mask: Mask::Aperture,
                depth: 0.25,
                scanlines: 0.85,
                glow: 0.2,
                ..PLAIN
            },
            Self::Composite => Look { signal: Signal::Composite, pixels: Pixels::Smooth, ..PLAIN },
            Self::Antenna => Look {
                signal: Signal::Antenna,
                pixels: Pixels::Smooth,
                mask: Mask::Dots,
                depth: 0.35,
                scanlines: 0.45,
                curve: 1.0,
                glow: 0.5,
                contrast: 0.95,
                saturation: 0.9,
                ..PLAIN
            },
            Self::Handheld => Look { mask: Mask::Lcd, blend: 0.35, saturation: 0.9, ..PLAIN },
            Self::Custom => return None,
        })
    }
}
