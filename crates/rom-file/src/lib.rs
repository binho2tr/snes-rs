//! Leitura de ROMs do disco, soltas ou dentro de um `.zip`.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use zip::ZipArchive;

const EXTENSIONS: [&str; 4] = ["sfc", "smc", "swc", "fig"];
/// Nenhuma ROM de SNES chega perto disto; evita abrir um zip malicioso.
const MAX_SIZE: u64 = 16 << 20;

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension().is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// O arquivo pode conter uma ROM?
pub fn is_supported(path: &Path) -> bool {
    has_extension(path, &EXTENSIONS) || has_extension(path, &["zip"])
}

/// Conteúdo da ROM. De um `.zip`, vem a primeira que houver.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    if !has_extension(path, &["zip"]) {
        return fs::read(path);
    }
    let mut archive = ZipArchive::new(File::open(path)?).map_err(io::Error::other)?;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(io::Error::other)?;
        let is_rom = entry.name().is_ok_and(|name| has_extension(Path::new(&*name), &EXTENSIONS));
        if is_rom {
            let mut data = Vec::new();
            entry.take(MAX_SIZE).read_to_end(&mut data)?;
            return Ok(data);
        }
    }
    Err(io::Error::new(io::ErrorKind::NotFound, "nenhuma ROM de SNES dentro do zip"))
}

/// Todas as ROMs de uma pasta e subpastas, em ordem, ou o próprio arquivo.
pub fn find(path: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    if path.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?.path();
            if entry.is_dir() || is_supported(&entry) {
                found.extend(find(&entry)?);
            }
        }
        found.sort();
    } else {
        found.push(path.to_owned());
    }
    Ok(found)
}
