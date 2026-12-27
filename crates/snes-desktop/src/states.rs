//! Estados guardados em disco: `estados/<jogo>/<lugar>.estado`, comprimidos, e
//! ao lado uma imagem da tela.

use std::fs;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::time::SystemTime;

use eframe::egui::ColorImage;
use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;

use crate::{library, store};

/// Maior estado aceito, já descomprimido.
const LIMIT: u64 = 32 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    /// Gravado ao sair do jogo.
    Auto,
    /// Das teclas F5 e F8.
    Quick,
    Numbered(u8),
}

impl Slot {
    /// Todos, na ordem em que aparecem.
    pub const ALL: [Self; 8] = [
        Self::Auto,
        Self::Quick,
        Self::Numbered(1),
        Self::Numbered(2),
        Self::Numbered(3),
        Self::Numbered(4),
        Self::Numbered(5),
        Self::Numbered(6),
    ];

    pub fn name(self) -> String {
        match self {
            Self::Auto => "Ao sair".into(),
            Self::Quick => "Rápido (F5)".into(),
            Self::Numbered(number) => format!("Lugar {number}"),
        }
    }

    fn file(self) -> String {
        match self {
            Self::Auto => "auto".into(),
            Self::Quick => "rapido".into(),
            Self::Numbered(number) => number.to_string(),
        }
    }
}

pub fn folder() -> PathBuf {
    store::folder().join("estados")
}

fn path(game: &str, slot: Slot, extension: &str) -> PathBuf {
    folder().join(game).join(format!("{}.{extension}", slot.file()))
}

/// Quando o estado foi guardado. `None` se o lugar está vazio.
pub fn saved_at(game: &str, slot: Slot) -> Option<SystemTime> {
    fs::metadata(path(game, slot, "estado")).ok()?.modified().ok()
}

pub fn image(game: &str, slot: Slot) -> Option<ColorImage> {
    library::load_image(&path(game, slot, "png")).ok()
}

pub fn save(game: &str, slot: Slot, state: &[u8], screen: &ColorImage) -> io::Result<()> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(state)?;
    store::write_safely(&path(game, slot, "estado"), &encoder.finish()?)?;
    let mut png = Vec::new();
    library::encode_png(screen, &mut png).map_err(io::Error::other)?;
    store::write_safely(&path(game, slot, "png"), &png)
}

/// O formato comprimido traz uma soma de verificação: arquivo estragado dá erro.
pub fn load(game: &str, slot: Slot) -> io::Result<Vec<u8>> {
    let file = fs::File::open(path(game, slot, "estado"))?;
    let mut state = Vec::new();
    ZlibDecoder::new(file)
        .take(LIMIT)
        .read_to_end(&mut state)
        .map_err(|_| io::Error::other("o arquivo do estado está danificado"))?;
    Ok(state)
}

pub fn remove(game: &str, slot: Slot) -> io::Result<()> {
    for extension in ["estado", "png"] {
        match fs::remove_file(path(game, slot, extension)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

/// Jogos com um estado de saída, para oferecer "Continuar".
pub fn resumable() -> Vec<String> {
    let entries = fs::read_dir(folder()).into_iter().flatten().flatten();
    entries
        .filter(|entry| entry.path().join("auto.estado").is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}
