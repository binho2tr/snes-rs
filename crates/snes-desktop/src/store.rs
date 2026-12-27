//! O que o programa guarda entre uma execução e outra: configurações, perfil,
//! histórico dos jogos e saves. Tudo em uma pasta só, fora da pasta das ROMs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs, io};

use serde::{Deserialize, Serialize};

use crate::video::{Filter, Look};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scale {
    /// Proporção da TV, o maior possível.
    Tv,
    /// Múltiplo inteiro da altura, sem linhas de tamanhos diferentes.
    Whole,
    /// Ocupa a janela toda.
    Stretch,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Language {
    Portuguese,
    English,
}

/// O que ilustra os jogos nas fileiras.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CoverStyle {
    Box,
    Screen,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextSize {
    Normal,
    Large,
    Larger,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub roms: Option<PathBuf>,
    pub fullscreen: bool,
    pub scale: Scale,
    pub filter: Filter,
    /// Ajustes do filtro personalizado.
    pub custom: Look,
    /// Opção que virou filtro na versão 0.9.
    #[serde(skip_serializing)]
    smooth: bool,
    pub show_fps: bool,
    /// Demonstração do jogo no destaque da tela inicial.
    pub preview: bool,
    pub volume: f32,
    pub sound: bool,
    /// Baixar caixas, dados e histórias da internet.
    pub download: bool,
    pub covers: CoverStyle,
    /// Idioma das histórias.
    pub language: Language,
    pub text_size: TextSize,
    /// Guardar o estado ao sair e continuar dali.
    pub resume: bool,
    pub gamepads: bool,
    /// Nome da tecla de cada botão, na ordem de `input::ACTIONS`.
    pub keys: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            roms: None,
            fullscreen: false,
            scale: Scale::Tv,
            filter: Filter::None,
            custom: Look::default(),
            smooth: false,
            show_fps: false,
            preview: true,
            volume: 1.0,
            sound: true,
            download: true,
            covers: CoverStyle::Box,
            language: Language::Portuguese,
            text_size: TextSize::Normal,
            resume: true,
            gamepads: true,
            keys: Vec::new(),
        }
    }
}

impl Config {
    /// Os ajustes de imagem em uso.
    pub fn look(&self) -> Look {
        self.filter.look().unwrap_or(self.custom)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    /// Cor do avatar quando não há foto.
    pub color: usize,
}

impl Default for Profile {
    fn default() -> Self {
        Self { name: "Jogador 1".into(), color: 0 }
    }
}

/// Histórico de um jogo.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub favorite: bool,
    /// Segundos desde 1970; zero se nunca foi jogado.
    pub last_played: u64,
    pub seconds: f64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub config: Config,
    pub profile: Profile,
    /// Pelo nome do arquivo da ROM, sem extensão.
    pub games: HashMap<String, Record>,
}

/// Pasta de dados do usuário. `SNES_RS_DADOS` permite escolher outra.
pub fn folder() -> PathBuf {
    let base = |name| env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    if let Some(folder) = base("SNES_RS_DADOS") {
        return folder;
    }
    let parent = if cfg!(windows) {
        base("APPDATA")
    } else {
        base("XDG_DATA_HOME").or_else(|| Some(base("HOME")?.join(".local/share")))
    };
    parent.unwrap_or_default().join("snes-rs")
}

pub fn photo_path() -> PathBuf {
    folder().join("perfil.png")
}

/// Grava ao lado e troca, para uma queda no meio não estragar o arquivo.
pub fn write_safely(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    fs::write(&temporary, data)?;
    fs::rename(&temporary, path)
}

impl Store {
    pub fn load() -> io::Result<Self> {
        let path = folder().join("config.json");
        match fs::read(&path) {
            Ok(data) => serde_json::from_slice(&data).map(Self::updated).or_else(|error| {
                // Não perde o arquivo com defeito: ele pode ter o histórico.
                fs::rename(&path, path.with_extension("json.com-defeito"))?;
                eprintln!("config.json: {error}");
                Ok(Self::default())
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    fn updated(mut self) -> Self {
        if self.config.smooth {
            (self.config.smooth, self.config.filter) = (false, Filter::Smooth);
        }
        self
    }

    pub fn save(&self) -> io::Result<()> {
        write_safely(&folder().join("config.json"), &serde_json::to_vec_pretty(self)?)
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_smooth_option_becomes_a_filter() {
        let load = |text: &str| serde_json::from_str::<Store>(text).map(Store::updated).unwrap();
        assert!(load(r#"{"config": {"smooth": true}}"#).config.filter == Filter::Smooth);
        assert!(load(r#"{"config": {"smooth": false}}"#).config.filter == Filter::None);
        let saved = serde_json::to_string(&load(r#"{"config": {"smooth": true}}"#)).unwrap();
        assert!(load(&saved).config.filter == Filter::Smooth);
    }
}
