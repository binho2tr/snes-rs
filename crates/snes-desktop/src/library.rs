//! A coleção: nomes apresentáveis, gêneros e capas.
//!
//! A capa é uma tela do próprio jogo, escolhida ao rodar a abertura em segundo
//! plano. Uma imagem com o nome da ROM na pasta `capas` tem preferência.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::{fs, io, thread};

use eframe::egui::{Color32, ColorImage, Context};
use serde::{Deserialize, Serialize};
use snes_core::{Cartridge, Console, Region};

use crate::queue::Queue;
use crate::session::picture;
use crate::store;

pub struct Game {
    pub path: PathBuf,
    /// Nome do arquivo sem extensão: identifica o jogo no histórico e nos saves.
    pub key: String,
    pub title: String,
    pub subtitle: String,
    /// Nome sob a capa: o subtítulo, quando o título se repete na coleção.
    pub label: String,
    /// Título e subtítulo em minúsculas, para a busca.
    pub search: String,
    pub genre: &'static str,
    pub portuguese: bool,
}

/// O que só se descobre abrindo a ROM.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Details {
    pub region: String,
    pub chip: Option<String>,
    /// Quadro em que a capa foi tirada, de onde a demonstração começa.
    pub frame: u32,
}

impl Game {
    fn new(path: PathBuf) -> Self {
        let key = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let name = clean_name(&key);
        let (title, subtitle) = name.split_once(" - ").unwrap_or((&name, ""));
        let search = name.to_lowercase();
        let tags = key.to_lowercase();
        Self {
            genre: genre(&search),
            portuguese: ["pt-br", "[t+bra", "[t+por", "brasil"].iter().any(|t| tags.contains(t)),
            label: title.into(),
            title: title.into(),
            subtitle: subtitle.into(),
            search,
            key,
            path,
        }
    }

    /// Para ordenar sem contar o artigo.
    fn order(&self) -> &str {
        self.search.strip_prefix("the ").unwrap_or(&self.search)
    }
}

/// Jogos da pasta e das subpastas, em ordem alfabética.
pub fn scan(folder: &Path) -> io::Result<Vec<Game>> {
    let mut games: Vec<_> = rom_file::find(folder)?.into_iter().map(Game::new).collect();
    games.sort_by(|a, b| a.order().cmp(b.order()));
    let mut titles = HashMap::<_, u32>::new();
    for game in &games {
        *titles.entry(game.title.clone()).or_default() += 1;
    }
    for game in games.iter_mut().filter(|game| !game.subtitle.is_empty()) {
        if titles[&game.title] > 1 {
            game.label.clone_from(&game.subtitle);
        }
    }
    Ok(games)
}

/// "Lost Vikings, The (USA) [!]" vira "The Lost Vikings".
pub fn clean_name(name: &str) -> String {
    let mut clean = String::new();
    let mut depth = 0;
    for letter in name.chars() {
        match letter {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ if depth <= 0 => clean.push(letter),
            _ => {}
        }
    }
    let lower = clean.to_lowercase();
    for extension in [".smc", ".sfc", ".fig", ".swc"] {
        if let Some(position) = lower.rfind(extension) {
            clean.truncate(position);
        }
    }
    let clean = clean.replace('_', " ");
    let mut words = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let article = words.split(" - ").next().and_then(|title| title.strip_suffix(", The"));
    if let Some(title) = article {
        words = format!("The {title}{}", &words[title.len() + ", The".len()..]);
    }
    if words.is_empty() { name.into() } else { words }
}

/// Gêneros na ordem das fileiras, com trechos dos nomes que os identificam.
/// O primeiro que casar vale; o que sobra é ação e plataforma.
const GENRES: [(&str, &[&str]); 10] = [
    (
        "RPG e aventura",
        &[
            "7th saga",
            "alcahest",
            "arcana",
            "brain lord",
            "brandish",
            "breath of fire",
            "chrono",
            "clock tower",
            "dragon quest",
            "saiya densetsu",
            "e.v.o.",
            "earthbound",
            "final fantasy",
            "front mission",
            "gaia",
            "inindo",
            "lord of the rings",
            "lufia",
            "magic knight",
            "mario rpg",
            "monstania",
            "ogre battle",
            "radical dreamers",
            "saga",
            "secret of",
            "seiken",
            "shadowrun",
            "spellcraft",
            "spell craft",
            "star ocean",
            "tales of",
            "tenchi",
            "terranigma",
            "zelda",
        ],
    ),
    (
        "Corrida",
        &[
            "battle cars",
            "biker mice",
            "f-zero",
            "gp-1",
            "kart",
            "lamborghini",
            "power drive",
            "racer",
            "racing",
            "top gear",
        ],
    ),
    (
        "Futebol e esportes",
        &[
            "b-ball",
            "baseball",
            "fifa",
            "futebol",
            "nba",
            "nfl",
            "nhl",
            "olympic",
            "side pocket",
            "soccer",
            "sports",
            "tennis",
            "tsubasa",
            "v-ball",
            "volley",
            "world cup",
        ],
    ),
    (
        "Luta",
        &[
            "bruce lee",
            "butoden",
            "dead dance",
            "endless duel",
            "fatal fury",
            "hyper dimension",
            "killer instinct",
            "mortal kombat",
            "ranma",
            "slam masters",
            "street fighter",
            "tournament fighters",
        ],
    ),
    (
        "Pancadaria",
        &[
            "battletoads",
            "captain america",
            "captain commando",
            "combatribes",
            "double dragon",
            "final fight",
            "iron commando",
            "king of dragons",
            "knights of the round",
            "marvel super heroes",
            "ninja turtles",
            "pirates of dark",
            "rushing beat",
            "sailor moon",
            "spider-man",
            "superman",
            "x-men",
        ],
    ),
    (
        "Naves e tiro",
        &[
            "aero fighters",
            "air cavalry",
            "aleste",
            "biometal",
            "choplifter",
            "firepower",
            "gradius",
            "r-type",
            "raiden",
            "star fox",
            "strike gunner",
            "u.n. squadron",
        ],
    ),
    (
        "Estratégia e quebra-cabeça",
        &[
            "aerobiz",
            "arkanoid",
            "bomberman",
            "brainies",
            "civilization",
            "harvest moon",
            "king arthur",
            "lemmings",
            "nakayoshi",
            "sim city",
            "simcity",
            "super morph",
            "tetris",
            "wonder project",
            "worms",
        ],
    ),
    (
        "Desenhos animados",
        &[
            "addams",
            "aladdin",
            "animaniacs",
            "bobby's",
            "bonkers",
            "bugs bunny",
            "daffy",
            "dragon's lair",
            "gadget",
            "goof troop",
            "jetsons",
            "jungle book",
            "lion king",
            "looney",
            "mickey",
            "popeye",
            "rocko",
            "scooby",
            "snoopy",
            "space ace",
            "speedy",
            "tiny toon",
            "tom and jerry",
        ],
    ),
    (
        "Direto do cinema",
        &[
            "alien",
            "cliffhanger",
            "cutthroat",
            "demolition man",
            "jurassic",
            "last action",
            "stargate",
            "star wars",
            "the mask",
            "timecop",
            "true lies",
        ],
    ),
    (ACTION, &[]),
];
pub const ACTION: &str = "Ação e plataforma";

/// Fileira de um gênero do banco do libretro, para os jogos que o nome não
/// identificou.
pub fn genre_from_database(genre: &str) -> &'static str {
    let name = match genre {
        "Role-playing (RPG)" | "Adventure" => "RPG e aventura",
        "Racing" => "Corrida",
        "Sports" => "Futebol e esportes",
        "Fighting" => "Luta",
        "Beat'em Up" => "Pancadaria",
        "Shoot'em Up" | "Shooter" => "Naves e tiro",
        "Strategy" | "Puzzle" | "Board" | "Simulation" => "Estratégia e quebra-cabeça",
        _ => ACTION,
    };
    genres().find(|known| *known == name).unwrap_or(ACTION)
}

pub fn genres() -> impl Iterator<Item = &'static str> {
    GENRES.iter().map(|(name, _)| *name)
}

fn genre(name: &str) -> &'static str {
    let matches = |words: &[&str]| words.iter().any(|word| name.contains(word));
    GENRES.iter().find(|(_, words)| matches(words)).map_or(ACTION, |(genre, _)| genre)
}

// --- Capas ----------------------------------------------------------------

pub struct Cover {
    pub key: String,
    pub image: Option<ColorImage>,
    /// A imagem é uma escolhida pelo usuário?
    pub custom: bool,
    pub details: Details,
}

/// Carrega e produz capas em segundo plano.
pub struct Covers {
    queue: Arc<Queue<PathBuf>>,
    results: Receiver<Cover>,
}

impl Covers {
    pub fn start(games: &[Game], ctx: &Context) -> Self {
        let jobs = games.iter().map(|game| (game.key.clone(), game.path.clone()));
        let queue = Arc::new(Queue::new(jobs));
        let (sender, results) = channel();
        // Metade dos núcleos, para a interface seguir lisa.
        let workers = thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 4);
        for _ in 0..workers {
            let (queue, sender, ctx) = (Arc::clone(&queue), sender.clone(), ctx.clone());
            thread::spawn(move || work(&queue, &sender, &ctx));
        }
        Self { queue, results }
    }

    /// Passa um jogo que está na tela para a frente da fila.
    pub fn hurry(&self, key: &str) {
        self.queue.hurry(key);
    }

    pub fn remaining(&self) -> usize {
        self.queue.remaining()
    }

    pub fn pause(&self, paused: bool) {
        self.queue.pause(paused);
    }

    pub fn finished(&self) -> impl Iterator<Item = Cover> {
        self.results.try_iter()
    }
}

impl Drop for Covers {
    fn drop(&mut self) {
        self.queue.close();
    }
}

fn work(queue: &Queue<PathBuf>, results: &Sender<Cover>, ctx: &Context) {
    while let Some((key, path)) = queue.next() {
        let cover = cover(&key, &path, &|| queue.is_closed()).unwrap_or_else(|error| {
            eprintln!("{}: {error}", path.display());
            Cover { key, image: None, custom: false, details: Details::default() }
        });
        if results.send(cover).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

pub fn custom_folder() -> PathBuf {
    store::folder().join("capas")
}

/// Guarda uma tela do jogo como capa própria.
pub fn set_custom_cover(
    key: &str,
    image: &ColorImage,
) -> Result<ColorImage, Box<dyn std::error::Error>> {
    let image = shrink(image.clone());
    let mut png = Vec::new();
    encode_png(&image, &mut png)?;
    // Uma capa em .png tem preferência sobre as de outros formatos.
    store::write_safely(&custom_folder().join(format!("{key}.png")), &png)?;
    Ok(image)
}

fn cache_folder() -> PathBuf {
    store::folder().join("telas")
}

/// Apaga as capas tiradas pelo programa. As da pasta `capas` ficam.
pub fn clear_cache() -> io::Result<()> {
    match fs::remove_dir_all(cache_folder()) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Tela guardada de um jogo, para experimentar os filtros.
pub fn screen(key: &str) -> Option<ColorImage> {
    load_image(&cache_folder().join(format!("{key}.png"))).ok()
}

fn cover(
    key: &str,
    rom: &Path,
    closed: &dyn Fn() -> bool,
) -> Result<Cover, Box<dyn std::error::Error>> {
    // Não dá para usar `with_extension`: o nome pode ter pontos.
    let cached = |extension: &str| cache_folder().join(format!("{key}.{extension}"));
    let custom = ["png", "jpg", "jpeg", "webp"]
        .into_iter()
        .find_map(|extension| load_image(&custom_folder().join(format!("{key}.{extension}"))).ok());
    let known = fs::read(cached("json")).ok().and_then(|d| serde_json::from_slice(&d).ok());
    if let Some(details) = known
        && let Some(image) = custom.clone().or_else(|| load_image(&cached("png")).ok())
    {
        return Ok(Cover {
            key: key.into(),
            image: Some(image),
            custom: custom.is_some(),
            details,
        });
    }
    let cart = Cartridge::load(&rom_file::read(rom)?)?;
    let details = Details {
        region: if cart.header.region == Region::Pal { "Europa" } else { "" }.into(),
        chip: cart.header.coprocessor.map(Into::into),
        frame: PREVIEW_START,
    };
    if custom.is_some() {
        return Ok(Cover { key: key.into(), image: custom, custom: true, details });
    }
    let (image, frame) = capture(cart, closed)?;
    let details = Details { frame, ..details };
    let mut png = Vec::new();
    encode_png(&image, &mut png)?;
    store::write_safely(&cached("png"), &png)?;
    store::write_safely(&cached("json"), &serde_json::to_vec(&details)?)?;
    Ok(Cover { key: key.into(), image: Some(image), custom: false, details })
}

/// Lê uma imagem, reduzida se for muito maior que o necessário.
pub fn load_image(path: &Path) -> Result<ColorImage, Box<dyn std::error::Error>> {
    load_reduced(path, 640)
}

/// Lê uma imagem com até `side` pontos no lado maior.
pub fn load_reduced(path: &Path, side: u32) -> Result<ColorImage, Box<dyn std::error::Error>> {
    let mut image = image::ImageReader::open(path)?.with_guessed_format()?.decode()?;
    if image.width().max(image.height()) > side {
        image = image.thumbnail(side, side);
    }
    let image = image.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Ok(ColorImage::from_rgba_unmultiplied(size, &image))
}

pub fn encode_png(image: &ColorImage, output: &mut Vec<u8>) -> image::ImageResult<()> {
    let bytes: Vec<u8> = image.pixels().iter().flat_map(|color| color.to_array()).collect();
    let [width, height] = image.resolution().map(|side| side as u32);
    image::ImageEncoder::write_image(
        image::codecs::png::PngEncoder::new(output),
        &bytes,
        width,
        height,
        image::ExtendedColorType::Rgba8,
    )
}

/// Quadros da abertura percorridos em busca de uma capa: 40 segundos.
const OPENING: u32 = 2400;

/// Início da demonstração de um jogo com capa própria, depois dos logotipos.
const PREVIEW_START: u32 = 600;

/// Roda a abertura e fica com a tela mais rica, em geral a do título. Devolve
/// também o quadro em que ela apareceu.
fn capture(
    cart: Cartridge,
    closed: &dyn Fn() -> bool,
) -> Result<(ColorImage, u32), Box<dyn std::error::Error>> {
    let mut console = Console::new(cart);
    let mut best = (0, 0, ColorImage::filled([256, 224], Color32::BLACK));
    for frame in 1..=OPENING {
        console.run_frame();
        console.system.apu.take_samples();
        if frame % 30 == 0 {
            if closed() {
                return Err("interrompido".into());
            }
            let image = picture(&console);
            let score = richness(&image);
            if score > best.0 {
                best = (score, frame, image);
            }
        }
    }
    Ok((shrink(best.2), best.1))
}

/// Cores diferentes, descontado o quanto uma só domina a tela.
fn richness(image: &ColorImage) -> usize {
    let mut counts = vec![0_usize; 1 << 15];
    for color in image.pixels() {
        let [r, g, b, _] = color.to_array().map(|channel| usize::from(channel >> 3));
        counts[r << 10 | g << 5 | b] += 1;
    }
    let colors = counts.iter().filter(|&&count| count > 0).count();
    let largest = counts.iter().max().copied().unwrap_or(0);
    colors * (image.pixels().len() - largest) / image.pixels().len()
}

/// Junta os pontos de alta resolução: 256 colunas bastam para uma capa.
fn shrink(image: ColorImage) -> ColorImage {
    let [width, height] = image.resolution();
    let (dx, dy) = (width / 256, if height > 240 { 2 } else { 1 });
    if (dx, dy) == (1, 1) {
        return image;
    }
    let size = [width / dx, height / dy];
    let average = |x: usize, y: usize| {
        let mut sum = [0_u32; 3];
        for point in (0..dx * dy).map(|i| (y * dy + i / dx) * width + x * dx + i % dx) {
            let [r, g, b, _] = image.pixels()[point].to_array();
            sum = [sum[0] + u32::from(r), sum[1] + u32::from(g), sum[2] + u32::from(b)];
        }
        let [r, g, b] = sum.map(|channel| (channel / (dx * dy) as u32) as u8);
        Color32::from_rgb(r, g, b)
    };
    let pixels = (0..size[0] * size[1]).map(|i| average(i % size[0], i / size[0])).collect();
    ColorImage::new(size, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nomes_ficam_apresentaveis() {
        let cases = [
            ("Lost Vikings, The (USA) [!]", "The Lost Vikings"),
            (
                "Addams Family, The - Pugsley's Scavenger Hunt (USA)",
                "The Addams Family - Pugsley's Scavenger Hunt",
            ),
            ("Alcahest (Japan).smc", "Alcahest"),
            ("Final Fantasy II (USA) (2)", "Final Fantasy II"),
            ("U.N. Squadron", "U.N. Squadron"),
            ("(demo)", "(demo)"),
        ];
        for (file, name) in cases {
            assert_eq!(clean_name(file), name);
        }
    }

    #[test]
    fn generos_pelos_nomes() {
        let cases = [
            ("Top Gear 3000", "Corrida"),
            ("Super Mario RPG - Legend of the Seven Stars", "RPG e aventura"),
            ("Dragon Ball Z - Hyper Dimension", "Luta"),
            ("Tiny Toon Adventures - Wacky Sports Challenge", "Futebol e esportes"),
            ("Super Metroid", ACTION),
        ];
        for (name, expected) in cases {
            assert_eq!(genre(&name.to_lowercase()), expected, "{name}");
        }
    }

    #[test]
    fn capa_reduz_a_alta_resolucao_pela_media() {
        let mut image = ColorImage::filled([512, 448], Color32::BLACK);
        image.pixels_mut()[0] = Color32::from_rgb(200, 100, 40);
        let small = shrink(image);
        assert_eq!(small.resolution(), [256, 224]);
        assert_eq!(small.pixels()[0], Color32::from_rgb(50, 25, 10));
    }
}
