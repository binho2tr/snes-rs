//! Dados dos jogos vindos da internet: a caixa, a ficha e a história.
//!
//! O banco do libretro identifica a ROM pelo CRC ou, no caso de traduções e
//! hacks, pelo nome, e dá a ficha e o nome da imagem da caixa. Os textos são da
//! Wikipédia em inglês e em português. Cada coisa é baixada uma vez e fica na
//! pasta de dados.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;
use std::{env, fs, thread};

use eframe::egui::{ColorImage, Context};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::library::{self, Game, clean_name};
use crate::net::{Client, Reply, encode};
use crate::queue::Queue;
use crate::store::{self, Language};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const DATABASE: &str =
    "https://raw.githubusercontent.com/libretro/libretro-database/master/metadat";
const BOXES: &str = "https://raw.githubusercontent.com/libretro-thumbnails/\
    Nintendo_-_Super_Nintendo_Entertainment_System/master/Named_Boxarts";
/// Quantas falhas seguidas fazem desistir até a próxima vez.
const PATIENCE: u32 = 4;
/// Lado maior da caixa mostrada nas fileiras.
const BOX_SIDE: u32 = 384;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Facts {
    /// Nome oficial. Vazio se o jogo não foi reconhecido.
    pub name: String,
    pub genre: String,
    pub developer: String,
    pub publisher: String,
    pub year: String,
    pub players: String,
    /// Há imagem da caixa?
    pub cover: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Article {
    pub title: String,
    pub summary: String,
    /// Seção de enredo; vazia se o artigo não tiver uma.
    pub story: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Texts {
    pub english: Option<Article>,
    pub portuguese: Option<Article>,
}

impl Texts {
    pub fn get(&self, language: Language) -> Option<&Article> {
        match language {
            Language::Portuguese => self.portuguese.as_ref(),
            Language::English => self.english.as_ref(),
        }
    }
}

pub enum News {
    Facts(String, Facts, Option<ColorImage>),
    Texts(String, Texts),
    Problem(String),
}

struct Job {
    path: PathBuf,
}

/// Busca em segundo plano: uma thread para as fichas, outra para os textos.
pub struct Catalog {
    facts: Arc<Queue<Job>>,
    texts: Arc<Queue<Job>>,
    news: Receiver<News>,
}

impl Catalog {
    pub fn start(games: &[Game], online: bool, ctx: &Context) -> Self {
        let queue = || {
            let jobs = games.iter().map(|game| (game.key.clone(), Job { path: game.path.clone() }));
            Arc::new(Queue::new(jobs))
        };
        let (facts, texts) = (queue(), queue());
        let (sender, news) = channel();
        let worker = |queue: &Arc<Queue<Job>>, run: fn(&Worker) -> Result<()>| {
            let queue = Arc::clone(queue);
            let worker = Worker { queue, news: sender.clone(), ctx: ctx.clone(), online };
            thread::spawn(move || {
                if let Err(error) = run(&worker) {
                    worker.queue.clear();
                    worker.tell(News::Problem(error.to_string()));
                }
            });
        };
        worker(&facts, fetch_facts);
        worker(&texts, fetch_texts);
        Self { facts, texts, news }
    }

    pub fn hurry(&self, key: &str) {
        self.facts.hurry(key);
        self.texts.hurry(key);
    }

    pub fn pause(&self, paused: bool) {
        self.facts.pause(paused);
        self.texts.pause(paused);
    }

    /// Jogos que ainda faltam: caixas e textos.
    pub fn remaining(&self) -> (usize, usize) {
        (self.facts.remaining(), self.texts.remaining())
    }

    pub fn news(&self) -> impl Iterator<Item = News> {
        self.news.try_iter()
    }
}

impl Drop for Catalog {
    fn drop(&mut self) {
        self.facts.close();
        self.texts.close();
    }
}

struct Worker {
    queue: Arc<Queue<Job>>,
    news: Sender<News>,
    ctx: Context,
    online: bool,
}

impl Worker {
    fn tell(&self, news: News) {
        _ = self.news.send(news); // Sem ninguém ouvindo, a fila já foi fechada
        self.ctx.request_repaint();
    }

    /// Pedido no ritmo do serviço. `None` se não existe ou se é hora de parar.
    fn get(
        &self,
        client: &mut Client,
        url: &str,
        query: &[(&str, &str)],
    ) -> Result<Option<Vec<u8>>> {
        let mut failures = 0;
        loop {
            if !self.queue.sleep(client.delay()) {
                return Ok(None);
            }
            let wait = match client.get(url, query) {
                Ok(Reply::Found(data)) => return Ok(Some(data)),
                Ok(Reply::Missing) => return Ok(None),
                Ok(Reply::Wait(time)) => time,
                Err(error) if failures + 1 >= PATIENCE => return Err(error),
                Err(_) => Duration::from_secs(5 << failures),
            };
            failures += 1;
            if failures > PATIENCE * 2 {
                return Err("o servidor continua pedindo para esperar".into());
            }
            if !self.queue.sleep(wait) {
                return Ok(None);
            }
        }
    }
}

// --- Arquivos ---------------------------------------------------------------

fn folder() -> PathBuf {
    store::folder().join("catalogo")
}

fn file(key: &str, suffix: &str) -> PathBuf {
    folder().join(format!("{key}{suffix}"))
}

pub fn box_path(key: &str) -> PathBuf {
    file(key, "-caixa.png")
}

fn read<T: for<'a> Deserialize<'a>>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn write<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    Ok(store::write_safely(path, &serde_json::to_vec(value)?)?)
}

/// Esquece o que não foi encontrado, para tentar de novo.
pub fn forget_missing(games: &[Game]) {
    for game in games {
        let facts: Option<Facts> = read(&file(&game.key, ".json"));
        if facts.is_some_and(|facts| !facts.cover) {
            _ = fs::remove_file(file(&game.key, ".json"));
        }
        let texts: Option<Texts> = read(&file(&game.key, "-textos.json"));
        if texts.is_some_and(|t| t.english.is_none() || t.portuguese.is_none()) {
            _ = fs::remove_file(file(&game.key, "-textos.json"));
        }
    }
}

// --- Nomes --------------------------------------------------------------------

/// Palavras de um nome sem acentos, artigos nem pontuação, com os números
/// romanos convertidos: "Final Fantasy III" e "Final Fantasy 3" são iguais.
fn words(name: &str) -> Vec<String> {
    let name = clean_name(name).to_lowercase().replace('&', " and ").replace(['\'', '’'], "");
    let plain: String = name.chars().map(without_accent).collect();
    plain
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !matches!(*word, "" | "the" | "and"))
        .map(|word| {
            let number = match word {
                "ii" => "2",
                "iii" => "3",
                "iv" => "4",
                "v" => "5",
                "vi" => "6",
                "vii" => "7",
                "viii" => "8",
                word => word,
            };
            number.to_owned()
        })
        .collect()
}

fn without_accent(letter: char) -> char {
    match letter {
        'á' | 'à' | 'â' | 'ã' | 'ä' | 'ā' => 'a',
        'é' | 'è' | 'ê' | 'ë' | 'ē' => 'e',
        'í' | 'ì' | 'î' | 'ï' | 'ī' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'ō' => 'o',
        'ú' | 'ù' | 'û' | 'ü' | 'ū' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        letter => letter,
    }
}

/// O quanto dois nomes se parecem, de 0 a 1. Números diferentes dão zero: uma
/// continuação não é o mesmo jogo.
fn similarity(a: &[String], b: &[String]) -> f64 {
    if a.concat() == b.concat() {
        return 1.0;
    }
    let set = |words: &[String]| words.iter().cloned().collect::<HashSet<_>>();
    let (a, b) = (set(a), set(b));
    let numbers = |words: &HashSet<String>| {
        words
            .iter()
            .filter(|w| w.bytes().all(|c| c.is_ascii_digit()))
            .cloned()
            .collect::<HashSet<_>>()
    };
    if numbers(&a) != numbers(&b) || a.is_empty() || b.is_empty() {
        return 0.0;
    }
    2.0 * a.intersection(&b).count() as f64 / (a.len() + b.len()) as f64
}

fn title_words(name: &str) -> Vec<String> {
    words(clean_name(name).split(" - ").next().unwrap_or_default())
}

// --- Fichas -------------------------------------------------------------------

struct Entry {
    name: String,
    crc: u32,
    words: Vec<String>,
    title: Vec<String>,
    /// Preferência entre versões do mesmo jogo; a menor vence.
    rank: (bool, usize, usize),
}

struct Database {
    entries: Vec<Entry>,
    by_crc: HashMap<u32, usize>,
    /// Gênero, desenvolvedora, publicadora, ano e jogadores, por CRC.
    details: [HashMap<u32, String>; 5],
}

/// Pasta do banco e o campo de interesse nela.
const DETAILS: [(&str, &str); 5] = [
    ("genre", "genre"),
    ("developer", "developer"),
    ("publisher", "publisher"),
    ("releaseyear", "releaseyear"),
    ("maxusers", "users"),
];

/// Nomes de arquivo comuns que o banco registra de outro jeito.
const ALIASES: [(&str, &str); 2] = [
    ("megaman & bass", "Rockman & Forte (Japan)"),
    ("spawn", "Todd McFarlane's Spawn - The Video Game (USA)"),
];

impl Database {
    /// Lê do disco, baixando o que faltar. `None` sem internet e sem cópia.
    fn open(worker: &Worker, client: &mut Client) -> Result<Option<Self>> {
        let mut load = |kind: &str| -> Result<Option<String>> {
            let path = store::folder().join("banco").join(format!("{kind}.dat"));
            if let Ok(text) = fs::read_to_string(&path) {
                return Ok(Some(text));
            }
            if !worker.online {
                return Ok(None);
            }
            let name = encode("Nintendo - Super Nintendo Entertainment System.dat");
            let Some(data) = worker.get(client, &format!("{DATABASE}/{kind}/{name}"), &[])? else {
                return Ok(None);
            };
            store::write_safely(&path, &data)?;
            Ok(Some(String::from_utf8_lossy(&data).into_owned()))
        };
        let Some(names) = load("no-intro")? else { return Ok(None) };
        let mut details: [HashMap<u32, String>; 5] = Default::default();
        for ((kind, field), map) in DETAILS.iter().zip(&mut details) {
            *map =
                parse(&load(kind)?.unwrap_or_default(), field).map(|(v, crc)| (crc, v)).collect();
        }
        Ok(Some(Self::new(&names, details)))
    }

    fn new(names: &str, details: [HashMap<u32, String>; 5]) -> Self {
        let entries: Vec<Entry> =
            parse(names, "name").map(|(name, crc)| Entry::new(name, crc)).collect();
        let by_crc = entries.iter().enumerate().map(|(i, entry)| (entry.crc, i)).collect();
        Self { entries, by_crc, details }
    }

    fn find(&self, key: &str, crc: u32) -> Option<&Entry> {
        if let Some(&index) = self.by_crc.get(&crc) {
            return Some(&self.entries[index]);
        }
        let name = clean_name(key).to_lowercase();
        let key = ALIASES.iter().find(|alias| alias.0 == name).map_or(key, |alias| alias.1);
        let (words, title) = (words(key), title_words(key));
        let score = |entry: &Entry| {
            let mut score = similarity(&words, &entry.words);
            // Um dos dois sem o subtítulo: "Contra III" é "Contra III - The Alien Wars".
            let short = words == title || entry.words == entry.title;
            if score > 0.0 && short && title.concat() == entry.title.concat() {
                score = score.max(0.9);
            }
            score
        };
        self.entries
            .iter()
            .map(|entry| (score(entry), entry))
            .filter(|(score, _)| *score >= 0.75)
            .max_by(|(a, x), (b, y)| a.total_cmp(b).then_with(|| y.rank.cmp(&x.rank)))
            .map(|(_, entry)| entry)
    }

    /// Outras versões do mesmo jogo, da preferida à menos.
    fn versions(&self, entry: &Entry) -> Vec<&Entry> {
        let mut same: Vec<_> = self.entries.iter().filter(|e| e.words == entry.words).collect();
        same.sort_by_key(|e| (e.crc != entry.crc, e.rank));
        same
    }

    fn facts(&self, entry: &Entry) -> Facts {
        let versions = self.versions(entry);
        let detail = |index: usize| {
            let map: &HashMap<u32, String> = &self.details[index];
            versions.iter().find_map(|e| map.get(&e.crc)).cloned().unwrap_or_default()
        };
        Facts {
            name: entry.name.clone(),
            genre: detail(0),
            developer: detail(1),
            publisher: detail(2),
            year: detail(3),
            players: detail(4),
            cover: false,
        }
    }
}

impl Entry {
    fn new(name: String, crc: u32) -> Self {
        const ODD: [&str; 10] = [
            "(Beta",
            "(Proto",
            "(Pirate",
            "(Unl",
            "(Aftermarket",
            "(Demo",
            "(Sample",
            "(Hack",
            "Virtual Console",
            "Collection",
        ];
        let region = ["USA", "World", "Europe", "Japan"].iter().position(|r| name.contains(r));
        let rank = (ODD.iter().any(|tag| name.contains(tag)), region.unwrap_or(9), name.len());
        Self { words: words(&name), title: title_words(&name), rank, name, crc }
    }
}

/// Pares do valor de `field` com o CRC, no formato do clrmamepro:
/// `game ( name "..." rom ( name "..." size 1 crc 1234ABCD ) )`
fn parse(text: &str, field: &str) -> impl Iterator<Item = (String, u32)> {
    text.split("\ngame (").skip(1).filter_map(move |game| {
        let line =
            |line: &str| line.trim().strip_prefix(field)?.strip_prefix(' ').map(str::to_owned);
        let value = game.lines().find_map(line)?;
        let (_, rest) = game.split_once("crc ")?;
        let crc = u32::from_str_radix(rest.get(..8)?, 16).ok()?;
        Some((value.trim_matches('"').to_owned(), crc))
    })
}

fn fetch_facts(worker: &Worker) -> Result<()> {
    let mut client = Client::new(Duration::from_millis(150));
    let mut database = None;
    while let Some((key, job)) = worker.queue.next() {
        let path = file(&key, ".json");
        let facts = match read::<Facts>(&path) {
            Some(facts) => facts,
            None => {
                if database.is_none() {
                    database = Database::open(worker, &mut client)?;
                }
                let Some(database) = &database else { return Ok(()) };
                let Some(facts) = identify(worker, &mut client, database, &key, &job.path)? else {
                    continue;
                };
                write(&path, &facts)?;
                facts
            }
        };
        let image = library::load_reduced(&box_path(&key), BOX_SIDE).ok();
        worker.tell(News::Facts(key, facts, image));
    }
    Ok(())
}

/// Reconhece a ROM e baixa a caixa. `None` se foi interrompido.
fn identify(
    worker: &Worker,
    client: &mut Client,
    database: &Database,
    key: &str,
    rom: &Path,
) -> Result<Option<Facts>> {
    let Ok(data) = rom_file::read(rom) else { return Ok(None) };
    // Copiadores punham 512 bytes na frente da ROM.
    let data = if data.len() % 1024 == 512 { &data[512..] } else { &data[..] };
    let Some(entry) = database.find(key, crc32fast::hash(data)) else {
        return Ok(Some(Facts::default()));
    };
    let mut facts = database.facts(entry);
    if !worker.online {
        return Ok(None);
    }
    for version in database.versions(entry).iter().take(4) {
        // O repositório troca os caracteres que não cabem em nomes de arquivo.
        let name =
            version.name.replace(['&', '*', '/', ':', '`', '<', '>', '?', '\\', '|', '"'], "_");
        let mut target = format!("{name}.png");
        // Uma imagem repetida é um atalho: um arquivo com o nome de outra.
        for _ in 0..3 {
            let url = format!("{BOXES}/{}", encode(&target));
            let Some(data) = worker.get(client, &url, &[])? else { break };
            if data.starts_with(b"\x89PNG") {
                store::write_safely(&box_path(key), &data)?;
                facts.cover = true;
                return Ok(Some(facts));
            }
            match std::str::from_utf8(&data) {
                Ok(link) if data.len() < 200 && link.trim().ends_with(".png") => {
                    target = link.trim().rsplit('/').next().unwrap_or_default().to_owned();
                }
                _ => break,
            }
        }
        if worker.queue.is_closed() {
            return Ok(None);
        }
    }
    Ok(Some(facts))
}

// --- Textos -------------------------------------------------------------------

/// Artigos com um nome que a busca não acharia.
const ARTICLES: [(&str, &str); 16] = [
    ("Aladdin", "Disney's Aladdin (SNES video game)"),
    ("Dragon Quest I & II", "Dragon Quest (video game)"),
    ("FIFA International Soccer", "FIFA International Soccer"),
    ("Final Fantasy II", "Final Fantasy IV"),
    ("Final Fantasy III", "Final Fantasy VI"),
    ("Lemmings", "Lemmings (video game)"),
    ("Mickey to Donald - Magical Adventure 3", "Disney's Magical Quest"),
    ("Mortal Kombat", "Mortal Kombat (1992 video game)"),
    ("Prince of Persia", "Prince of Persia (1989 video game)"),
    ("Raiden Trad", "Raiden (video game)"),
    ("Space Ace", "Space Ace"),
    ("Street Fighter II Turbo", "Street Fighter II Turbo"),
    ("The Great Circus Mystery Starring Mickey & Minnie", "Disney's Magical Quest"),
    ("The Magical Quest Starring Mickey Mouse", "Disney's Magical Quest"),
    ("Worms", "Worms (1995 video game)"),
    ("Tenchi Muyou! - Game Hen", "Tenchi Muyo! Game Hen"),
];

/// Pontos a partir dos quais um artigo é certamente do jogo.
const SURE: f64 = 4.0;
const ENOUGH: f64 = 2.8;

struct Wikipedia<'a> {
    worker: &'a Worker,
    client: Client,
}

/// Um resultado da API.
struct Page {
    title: String,
    description: String,
    extract: String,
    portuguese: Option<String>,
}

fn fetch_texts(worker: &Worker) -> Result<()> {
    // Um pedido por segundo, como pede a etiqueta da API.
    let interval =
        Duration::from_millis(if env::var_os("SNES_RS_WIKIPEDIA").is_some() { 1 } else { 1000 });
    let mut wikipedia = Wikipedia { worker, client: Client::new(interval) };
    while let Some((key, _)) = worker.queue.next() {
        let path = file(&key, "-textos.json");
        let texts = match read::<Texts>(&path) {
            Some(texts) => texts,
            None if !worker.online => continue,
            None => {
                // A ficha dá o nome oficial. Se ainda não chegou, vale o do arquivo.
                let facts: Facts = read(&file(&key, ".json")).unwrap_or_default();
                let name = clean_name(if facts.name.is_empty() { &key } else { &facts.name });
                let texts = wikipedia.texts(&name, &facts.year)?;
                if worker.queue.is_closed() {
                    return Ok(());
                }
                write(&path, &texts)?;
                texts
            }
        };
        worker.tell(News::Texts(key, texts));
    }
    Ok(())
}

impl Wikipedia<'_> {
    fn query(&mut self, language: &str, parameters: &[(&str, &str)]) -> Result<Vec<Page>> {
        let base = env::var("SNES_RS_WIKIPEDIA")
            .unwrap_or_else(|_| "https://{idioma}.wikipedia.org/w/api.php".into());
        let mut query = vec![
            ("action", "query"),
            ("format", "json"),
            ("formatversion", "2"),
            ("redirects", "1"),
            ("explaintext", "1"),
        ];
        query.extend(parameters);
        let url = base.replace("{idioma}", language);
        let Some(data) = self.worker.get(&mut self.client, &url, &query)? else {
            return Ok(Vec::new());
        };
        let reply: Value = serde_json::from_slice(&data)?;
        if let Some(error) = reply["error"]["code"].as_str() {
            return Err(format!("a Wikipédia respondeu “{error}”").into());
        }
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let pages = reply["query"]["pages"].as_array().cloned().unwrap_or_default();
        Ok(pages
            .iter()
            .filter(|page| page["missing"] != true && page["pageprops"]["disambiguation"].is_null())
            .map(|page| Page {
                title: text(&page["title"]),
                description: text(&page["description"]),
                extract: text(&page["extract"]),
                portuguese: page["langlinks"][0]["title"].as_str().map(str::to_owned),
            })
            .collect())
    }

    /// Começo e artigo em português de cada página, para escolher a certa.
    fn candidates(&mut self, parameters: &[(&str, &str)]) -> Result<Vec<Page>> {
        let mut query = vec![
            ("prop", "extracts|langlinks|description|pageprops"),
            ("exintro", "1"),
            ("exlimit", "20"),
            ("lllang", "pt"),
            ("lllimit", "50"),
            ("ppprop", "disambiguation"),
        ];
        query.extend(parameters);
        self.query("en", &query)
    }

    fn find(&mut self, name: &str, year: &str) -> Result<Option<Page>> {
        if let Some((_, title)) = ARTICLES.iter().find(|(game, _)| *game == name) {
            return Ok(self.candidates(&[("titles", title)])?.pop());
        }
        let full = name.replace(" - ", ": ");
        let short = name.split(" - ").next().unwrap_or(name);
        let mut titles = vec![format!("{full} (video game)"), full.clone()];
        if !year.is_empty() {
            titles.push(format!("{short} ({year} video game)"));
        }
        titles.extend([format!("{short} (video game)"), short.to_owned()]);
        let mut seen = HashSet::new();
        titles.retain(|title| seen.insert(title.clone()));

        let best = |pages: Vec<Page>| {
            let rated = pages.into_iter().map(|page| (rate(&page, name), page));
            rated.max_by(|a, b| a.0.total_cmp(&b.0))
        };
        let direct = best(self.candidates(&[("titles", &titles.join("|"))])?);
        if let Some((score, page)) = direct {
            if score >= SURE {
                return Ok(Some(page));
            }
            let found = best(self.search(name)?);
            return Ok(match found {
                Some((other, better)) if other > score + 0.5 && other >= ENOUGH => Some(better),
                _ if score >= ENOUGH => Some(page),
                _ => None,
            });
        }
        Ok(best(self.search(name)?).filter(|(score, _)| *score >= ENOUGH).map(|(_, page)| page))
    }

    fn search(&mut self, name: &str) -> Result<Vec<Page>> {
        let text = format!("{} Super Nintendo video game", name.replace(" - ", " "));
        let mut pages =
            self.candidates(&[("generator", "search"), ("gsrsearch", &text), ("gsrlimit", "8")])?;
        pages.retain(|page| {
            closeness(&page.title, name) >= 0.6 && !page.title.starts_with("List of")
        });
        Ok(pages)
    }

    /// O artigo inteiro, reduzido ao resumo e ao enredo.
    fn article(&mut self, language: &str, title: &str, plots: &[&str]) -> Result<Option<Article>> {
        let query = [("prop", "extracts"), ("exsectionformat", "wiki"), ("titles", title)];
        let Some(page) = self.query(language, &query)?.pop() else { return Ok(None) };
        let (summary, story) = split_article(&page.extract, plots);
        if summary.is_empty() {
            return Ok(None);
        }
        Ok(Some(Article { title: page.title, summary, story }))
    }

    fn texts(&mut self, name: &str, year: &str) -> Result<Texts> {
        let Some(page) = self.find(name, year)? else { return Ok(Texts::default()) };
        let english = ["Plot", "Story", "Synopsis", "Premise", "Setting", "Plot and setting"];
        let portuguese = ["Enredo", "Trama", "Sinopse", "História"];
        Ok(Texts {
            english: self.article("en", &page.title, &english)?,
            portuguese: match &page.portuguese {
                Some(title) => self.article("pt", title, &portuguese)?,
                None => None,
            },
        })
    }
}

/// Semelhança entre o título de um artigo e o nome do jogo, com ou sem o
/// subtítulo.
fn closeness(title: &str, name: &str) -> f64 {
    let page = words(title);
    similarity(&page, &words(name)).max(similarity(&page, &title_words(name)) * 0.8)
}

/// Pontua uma página: tem de ser de um jogo, de preferência deste console.
fn rate(page: &Page, name: &str) -> f64 {
    let contains = |text: &str, terms: &[&str]| terms.iter().any(|term| text.contains(term));
    let description = page.description.to_lowercase();
    let start: String = page.extract.chars().take(500).collect::<String>().to_lowercase();
    let described = contains(&description, &["video game", "fighting game"]);
    let kinds = [
        "video game",
        "platform game",
        "arcade game",
        "fighting game",
        "racing game",
        "puzzle game",
        "shooter",
        "role-playing game",
        "beat 'em up",
    ];
    if !described && !contains(&start, &kinds) {
        return 0.0;
    }
    let mut score = 2.0;
    if described {
        score += 1.0;
    }
    if contains(&description, &["series", "franchise", "character"]) {
        score -= 1.0;
    }
    if contains(&page.extract, &["Super Nintendo", "SNES", "Super Famicom", "Super NES"]) {
        score += 2.0;
    }
    score + closeness(&page.title, name)
}

/// Separa o começo do artigo e a primeira seção com um dos títulos dados.
fn split_article(text: &str, sections: &[&str]) -> (String, String) {
    let heading = |line: &str| {
        let level = line.bytes().take_while(|&c| c == b'=').count();
        (level >= 2 && line.trim_end().ends_with('='))
            .then(|| (level, line.trim_matches(['=', ' ']).to_owned()))
    };
    let mut summary = Vec::new();
    let mut found: Vec<(usize, Vec<&str>)> = Vec::new();
    // Nível da seção aberta e sua posição na ordem de preferência.
    let mut open: Option<usize> = None;
    let mut started = false;
    for line in text.lines() {
        if let Some((level, title)) = heading(line) {
            started = true;
            if open.is_none_or(|current| level <= current) {
                open = None;
                if let Some(order) = sections.iter().position(|s| *s == title) {
                    open = Some(level);
                    found.push((order, Vec::new()));
                }
            }
        } else if open.is_some() {
            if let Some((_, lines)) = found.last_mut() {
                lines.push(line);
            }
        } else if !started {
            summary.push(line);
        }
    }
    found.retain(|(_, lines)| lines.iter().any(|line| line.len() > 40));
    let story = found.into_iter().min_by_key(|(order, _)| *order).map(|(_, lines)| lines);
    (tidy(&summary, 1600), tidy(&story.unwrap_or_default(), 5000))
}

/// Parágrafos limpos, até um limite de letras, sem cortar no meio.
fn tidy(lines: &[&str], limit: usize) -> String {
    let mut text = String::new();
    for line in lines {
        let line = line.replace(" ()", "").replace("( ", "(").replace(" ;", ";");
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            continue;
        }
        if !text.is_empty() {
            if text.len() + line.len() > limit {
                break;
            }
            text.push_str("\n\n");
        }
        text.push_str(&line);
    }
    text
}

/// Resumos próprios para jogos sem artigo em português: `nome<TAB>texto`.
pub fn own_summary(name: &str) -> Option<&'static str> {
    let name = words(name).concat();
    include_str!("../assets/resumos.tsv")
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .find(|(game, _)| words(game).concat() == name)
        .map(|(_, text)| text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database() -> Database {
        let game = |name: &str, crc: &str| {
            format!(
                "game (\n\tname \"{name}\"\n\tregion \"X\"\n\trom ( name \"{name}.sfc\" size 1 crc {crc} md5 0 )\n)\n"
            )
        };
        let text: String = [
            game("Contra III - The Alien Wars (USA)", "00000001"),
            game("Spider-Man (USA)", "00000002"),
            game("Venom - Spider-Man - Separation Anxiety (USA)", "00000003"),
            game("Final Fight (USA)", "00000004"),
            game("Final Fight 2 (Europe)", "00000005"),
            game("Final Fight 2 (USA)", "00000006"),
            game("SimCity (USA)", "00000007"),
            game("Lost Vikings, The (USA)", "00000008"),
        ]
        .concat();
        let years =
            "x\ngame (\n\tcomment \"a\"\n\treleaseyear \"1993\"\n\trom ( crc 00000006 )\n)\n";
        let mut details: [HashMap<u32, String>; 5] = Default::default();
        details[3] = parse(years, "releaseyear").map(|(v, crc)| (crc, v)).collect();
        Database::new(&format!("clrmamepro ()\n\n{text}"), details)
    }

    #[test]
    fn reconhece_pelo_crc_e_pelo_nome() {
        let database = database();
        let find = |key, crc| database.find(key, crc).map(|entry| entry.name.as_str());
        assert_eq!(find("qualquer", 4), Some("Final Fight (USA)"));
        assert_eq!(find("Contra III", 0), Some("Contra III - The Alien Wars (USA)"));
        assert_eq!(find("Final Fight II (PT-BR)", 0), Some("Final Fight 2 (USA)"));
        assert_eq!(find("Sim City", 0), Some("SimCity (USA)"));
        assert_eq!(find("The Lost Vikings [T+Bra]", 0), Some("Lost Vikings, The (USA)"));
        let venom = "Spider-Man & Venom - Separation Anxiety (USA)";
        assert_eq!(find(venom, 0), Some("Venom - Spider-Man - Separation Anxiety (USA)"));
        assert_eq!(find("Final Fight 3 (USA)", 0), None);
        assert_eq!(find("Jogo Inventado", 0), None);
    }

    #[test]
    fn a_ficha_junta_as_versoes_do_jogo() {
        let database = database();
        let entry = database.find("Final Fight 2 (Europe)", 5).unwrap();
        assert_eq!(entry.name, "Final Fight 2 (Europe)");
        assert_eq!(database.facts(entry).year, "1993");
    }

    #[test]
    fn separa_o_resumo_e_o_enredo() {
        let text = "Um jogo ().\nSegundo parágrafo.\n\n== História ==\nO desenvolvimento levou dois \
                    anos e envolveu vinte pessoas.\n== Enredo ==\nTudo começa em uma vila distante \
                    do reino.\n=== Personagens ===\nO herói e a irmã partem ao amanhecer do dia.\n\
                    == Recepção ==\nBoa.";
        let (summary, story) = split_article(text, &["Enredo", "História"]);
        assert_eq!(summary, "Um jogo.\n\nSegundo parágrafo.");
        assert!(story.starts_with("Tudo começa") && story.ends_with("do dia."), "{story}");
    }

    #[test]
    fn artigo_do_jogo_vence_o_da_serie() {
        let page = |title: &str, description: &str, extract: &str| Page {
            title: title.into(),
            description: description.into(),
            extract: extract.into(),
            portuguese: None,
        };
        let game = page(
            "F-Zero (video game)",
            "1990 racing game",
            "A 1990 racing game for the Super Nintendo.",
        );
        let series = page("F-Zero", "Video game series", "A series of racing games.");
        let film = page("The Mask", "1994 film", "A comedy film.");
        assert!(rate(&game, "F-Zero") >= SURE);
        assert!(rate(&game, "F-Zero") > rate(&series, "F-Zero"));
        assert_eq!(rate(&film, "The Mask"), 0.0);
        let sequel = page("Mortal Kombat 3", "1995 video game", "For the Super Nintendo.");
        assert_eq!(closeness(&sequel.title, "Mortal Kombat"), 0.0);
    }
}
