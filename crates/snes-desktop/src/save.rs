//! SRAM do cartucho em `saves/<rom>.srm`, na pasta de dados do programa.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

use crate::store;

/// Quadros entre verificações: cerca de 5 segundos.
const INTERVAL: u32 = 300;

pub struct SaveFile {
    path: PathBuf,
    saved: Vec<u8>,
    countdown: u32,
}

impl SaveFile {
    /// Carrega o save existente em `sram`.
    pub fn open(rom: &Path, sram: &mut [u8]) -> io::Result<Self> {
        let mut name = rom.file_stem().unwrap_or_default().to_owned();
        name.push(".srm");
        let path = store::folder().join("saves").join(&name);
        if sram.is_empty() {
            return Ok(Self { path, saved: Vec::new(), countdown: INTERVAL });
        }
        // Até a versão 0.6 os saves ficavam na pasta de onde se abria o programa.
        let old = old_folders().map(|folder| folder.join("saves").join(&name));
        let source = [path.clone()].into_iter().chain(old).find(|path| path.is_file());
        if let Some(source) = source {
            let data = fs::read(&source)?;
            if data.len() != sram.len() {
                let message = format!(
                    "{} tem {} bytes, mas o jogo usa {}. Mova o arquivo para continuar.",
                    source.display(),
                    data.len(),
                    sram.len()
                );
                return Err(io::Error::new(io::ErrorKind::InvalidData, message));
            }
            sram.copy_from_slice(&data);
            if source != path {
                store::write_safely(&path, &data)?; // O original fica onde está
            }
        }
        Ok(Self { path, saved: sram.to_vec(), countdown: INTERVAL })
    }

    /// Chamar a cada quadro: grava de tempos em tempos, se algo mudou.
    pub fn update(&mut self, sram: &[u8]) -> io::Result<()> {
        self.countdown -= 1;
        if self.countdown == 0 {
            self.countdown = INTERVAL;
            self.flush(sram)?;
        }
        Ok(())
    }

    /// Antes de restaurar um estado, que traz um save antigo junto: guarda o
    /// atual em `<rom>.srm.antes`.
    pub fn back_up(&self, sram: &[u8]) -> io::Result<()> {
        if sram.is_empty() || !self.path.is_file() {
            return Ok(());
        }
        let mut path = self.path.clone().into_os_string();
        path.push(".antes");
        store::write_safely(Path::new(&path), sram)
    }

    pub fn flush(&mut self, sram: &[u8]) -> io::Result<()> {
        if sram != self.saved {
            store::write_safely(&self.path, sram)?;
            self.saved = sram.to_vec();
        }
        Ok(())
    }
}

/// A pasta atual e as que contêm o executável (`target/release` e acima).
fn old_folders() -> impl Iterator<Item = PathBuf> {
    let program = env::current_exe().unwrap_or_default();
    let above: Vec<_> = program.ancestors().skip(1).take(3).map(Path::to_owned).collect();
    env::current_dir().into_iter().chain(above)
}
