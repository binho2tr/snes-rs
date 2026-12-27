//! Estado do programa e a passagem entre as telas.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{fs, io};

use eframe::egui::{
    self, Align2, Color32, ColorImage, Context, CornerRadius, Id, Key, Pos2, Rect, Sense,
    TextureHandle, TextureOptions, Ui, UiBuilder, Vec2, ViewportCommand, vec2,
};

use super::details::Details as DetailsScreen;
use super::home::Home;
use super::menu::Menu;
use super::options::Options;
use super::picture::Picture;
use super::player::Player;
use super::theme::{self, Icon};
use crate::catalog::{self, Catalog, Facts, News, Texts};
use crate::input::{self, Input, Nav};
use crate::library::{self, Covers, Details, Game};
use crate::session::Session;
use crate::states::{self, Slot};
use crate::store::{self, CoverStyle, Language, Record, Store, TextSize};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Home,
    /// Todos os jogos, com a busca.
    All,
    /// Um jogo: ficha, história e estados guardados.
    Details,
    Settings,
    Profile,
    Player,
}

/// Itens do topo, na ordem em que a seleção passa por eles.
const HEADER: [Screen; 5] =
    [Screen::Home, Screen::All, Screen::All, Screen::Settings, Screen::Profile];
const SEARCH: usize = 2;
pub const HEADER_HEIGHT: f32 = 68.0;
pub const MARGIN: f32 = 48.0;

/// Capa carregada e o que se sabe da ROM.
pub struct Art {
    /// A tela do jogo ou a capa que a pessoa escolheu.
    pub texture: Option<TextureHandle>,
    pub custom: bool,
    pub details: Details,
}

/// Jogo a abrir e, se for o caso, o estado de onde continuar.
pub struct Launch {
    pub path: PathBuf,
    pub resume: Option<Slot>,
}

/// Texto sobre um jogo, pronto para mostrar.
pub struct Reading {
    /// Aviso sobre o idioma.
    pub note: Option<String>,
    pub summary: String,
    pub story: String,
    pub source: String,
}

struct Toast {
    text: String,
    until: Instant,
}

/// Dados que todas as telas usam.
pub struct Shared {
    pub store: Store,
    pub games: Vec<Game>,
    pub art: HashMap<String, Art>,
    pub covers: Option<Covers>,
    pub catalog: Option<Catalog>,
    pub facts: HashMap<String, Facts>,
    pub texts: HashMap<String, Texts>,
    pub boxes: HashMap<String, TextureHandle>,
    /// Jogos com um estado de saída guardado.
    resumable: HashSet<String>,
    pub photo: Option<TextureHandle>,
    /// A imagem do jogo, ou a amostra na tela dos filtros.
    pub picture: Picture,
    pub input: Input,
    pub keys: Vec<Key>,
    pub search: String,
    pub search_focus: bool,
    /// Seleção no topo da tela, se estiver lá.
    pub header: Option<usize>,
    pub screen: Screen,
    /// De onde se abriu a tela de um jogo.
    pub previous: Screen,
    /// Jogo da tela de detalhes, na lista de jogos.
    pub current: usize,
    /// Há um jogo em pausa atrás das configurações?
    pub in_game: bool,
    pub launch: Option<Launch>,
    toast: Option<Toast>,
}

pub struct App {
    shared: Shared,
    home: Home,
    details: DetailsScreen,
    options: Options,
    /// Menu do emulador, sobre qualquer tela fora do jogo.
    menu: Option<Menu>,
    player: Option<Player>,
    fullscreen: bool,
}

impl Shared {
    pub fn toast(&mut self, text: impl Into<String>) {
        self.toast =
            Some(Toast { text: text.into(), until: Instant::now() + Duration::from_secs(4) });
    }

    pub fn save(&mut self) {
        if let Err(error) = self.store.save() {
            self.toast(format!("Não consegui gravar as configurações: {error}"));
        }
    }

    pub fn record(&self, key: &str) -> Record {
        self.store.games.get(key).cloned().unwrap_or_default()
    }

    pub fn toggle_favorite(&mut self, key: &str) {
        let record = self.store.games.entry(key.into()).or_default();
        record.favorite = !record.favorite;
        self.save();
    }

    /// Lê a pasta de ROMs e começa a buscar as capas.
    pub fn open_library(&mut self, ctx: &Context) {
        self.covers = None;
        self.catalog = None;
        self.art.clear();
        self.facts.clear();
        self.texts.clear();
        self.boxes.clear();
        self.games.clear();
        let Some(folder) = &self.store.config.roms else { return };
        match library::scan(folder) {
            Ok(games) => {
                self.covers = Some(Covers::start(&games, ctx));
                self.games = games;
                self.start_catalog(ctx);
            }
            Err(error) => {
                let message = format!("Não consegui ler {}: {error}", folder.display());
                self.toast(message);
            }
        }
    }

    /// Lê o que já foi baixado e, se for permitido, busca o que falta.
    pub fn start_catalog(&mut self, ctx: &Context) {
        self.catalog = None;
        self.catalog = Some(Catalog::start(&self.games, self.store.config.download, ctx));
    }

    fn collect_news(&mut self, ctx: &Context) {
        let Some(catalog) = &self.catalog else { return };
        let news: Vec<_> = catalog.news().collect();
        for news in news {
            match news {
                News::Facts(key, facts, image) => {
                    if let Some(image) = image {
                        let texture = ctx.load_texture(&key, image, TextureOptions::LINEAR);
                        self.boxes.insert(key.clone(), texture);
                    }
                    // O nome do arquivo não disse o gênero: vale o do banco.
                    if let Some(game) = self.games.iter_mut().find(|game| game.key == key)
                        && game.genre == library::ACTION
                    {
                        game.genre = library::genre_from_database(&facts.genre);
                    }
                    self.facts.insert(key, facts);
                }
                News::Texts(key, texts) => _ = self.texts.insert(key, texts),
                News::Problem(error) => {
                    eprintln!("catálogo: {error}");
                    self.toast(
                        "Não consegui baixar tudo da internet. Tento de novo na próxima vez que \
                         o programa abrir",
                    );
                }
            }
        }
    }

    /// Passa este jogo à frente nas filas.
    pub fn hurry(&self, key: &str) {
        if !self.texts.contains_key(key)
            && let Some(catalog) = &self.catalog
        {
            catalog.hurry(key);
        }
    }

    pub fn is_fetching(&self) -> bool {
        self.store.config.download
            && self.catalog.as_ref().is_some_and(|catalog| catalog.remaining() != (0, 0))
    }

    /// Quantos jogos têm o que ler.
    pub fn with_text(&self) -> usize {
        self.games.iter().filter(|game| self.reading(&game.key).is_some()).count()
    }

    pub fn resumes(&self, key: &str) -> bool {
        self.resumable.contains(key)
    }

    /// Imagem do jogo nas fileiras, conforme a preferência.
    pub fn cover(&self, key: &str) -> Option<&TextureHandle> {
        let art = self.art.get(key);
        let screen = art.and_then(|art| art.texture.as_ref());
        if art.is_some_and(|art| art.custom) || self.store.config.covers == CoverStyle::Screen {
            return screen;
        }
        self.boxes.get(key).or(screen)
    }

    /// O texto no idioma escolhido ou, se não houver, o que existir.
    pub fn reading(&self, key: &str) -> Option<Reading> {
        let wanted = self.store.config.language;
        let texts = self.texts.get(key);
        let article = |language| texts.and_then(|texts: &Texts| texts.get(language));
        let of = |article: &catalog::Article, note: Option<&str>| Reading {
            note: note.map(Into::into),
            summary: article.summary.clone(),
            story: article.story.clone(),
            source: format!("Fonte: Wikipédia, “{}”, CC BY-SA 4.0", article.title),
        };
        if let Some(article) = article(wanted) {
            return Some(of(article, None));
        }
        if wanted == Language::English {
            let note = "Ainda não há texto em inglês; este é o em português.";
            return article(Language::Portuguese).map(|article| of(article, Some(note)));
        }
        let name = self.facts.get(key).map_or("", |facts| &facts.name);
        let own = catalog::own_summary(name).map(|summary| Reading {
            note: None,
            summary: summary.into(),
            story: String::new(),
            source: "Resumo do snes-rs. A história completa está em inglês, no botão English."
                .into(),
        });
        own.map(|mut own| {
            if article(Language::English).is_none() {
                own.source = "Resumo do snes-rs.".into();
            }
            own
        })
        .or_else(|| {
            let note = "Este jogo não tem artigo em português; este é o em inglês.";
            article(Language::English).map(|article| of(article, Some(note)))
        })
    }

    pub fn open_details(&mut self, game: usize) {
        self.previous = self.screen;
        self.current = game;
        self.screen = Screen::Details;
        self.header = None;
    }

    /// Começa de onde parou, se houver um estado de saída.
    pub fn play(&mut self, game: usize) {
        let game = &self.games[game];
        let resume = self.resumes(&game.key).then_some(Slot::Auto);
        self.launch = Some(Launch { path: game.path.clone(), resume });
    }

    pub fn toggle_fullscreen(&mut self) {
        self.store.config.fullscreen = !self.store.config.fullscreen;
        self.save();
    }

    fn update_resumable(&mut self) {
        self.resumable = states::resumable().into_iter().collect();
    }

    pub fn choose_folder(&mut self, ctx: &Context) {
        let mut dialog = rfd::FileDialog::new().set_title("Pasta das ROMs");
        if let Some(folder) = &self.store.config.roms {
            dialog = dialog.set_directory(folder);
        }
        if let Some(folder) = dialog.pick_folder() {
            self.store.config.roms = Some(folder);
            self.save();
            self.open_library(ctx);
        }
    }

    pub fn load_photo(&mut self, ctx: &Context) {
        self.photo = library::load_image(&store::photo_path())
            .ok()
            .map(|image| ctx.load_texture("foto", image, TextureOptions::LINEAR));
    }

    /// Recorta o centro da imagem em um quadrado e guarda uma cópia.
    pub fn choose_photo(&mut self, ctx: &Context) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Foto do perfil")
            .add_filter("Imagens", &["png", "jpg", "jpeg", "webp"])
            .pick_file()
        else {
            return;
        };
        let result = library::load_image(&path).and_then(|image| {
            let mut png = Vec::new();
            library::encode_png(&square(&image), &mut png)?;
            Ok(store::write_safely(&store::photo_path(), &png)?)
        });
        match result {
            Ok(()) => self.load_photo(ctx),
            Err(error) => self.toast(format!("Não consegui usar essa imagem: {error}")),
        }
    }

    pub fn remove_photo(&mut self) {
        match fs::remove_file(store::photo_path()) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                self.toast(format!("Não consegui remover a foto: {error}"));
            }
            _ => self.photo = None,
        }
    }

    /// Topo comum às telas. Devolve se a seleção continua nele.
    pub fn show_header(&mut self, ui: &mut Ui, nav: &mut Nav) {
        if let Some(selected) = self.header {
            let last = HEADER.len() - 1;
            if nav.left {
                self.header = Some(selected.saturating_sub(1));
            }
            if nav.right {
                self.header = Some((selected + 1).min(last));
            }
            if nav.accept {
                self.open_header(selected);
            } else if nav.down || nav.back {
                self.header = None;
            }
            *nav = Nav { menu: nav.menu, ..Nav::default() };
        }

        let screen = ui.ctx().content_rect();
        let middle = screen.top() + HEADER_HEIGHT / 2.0;
        let painter = ui.painter().clone();
        let mark = painter.text(
            Pos2::new(screen.left() + MARGIN, middle),
            Align2::LEFT_CENTER,
            "SNES-RS",
            theme::title(29.0),
            theme::ACCENT,
        );

        let mut x = mark.right() + 36.0;
        for (index, label) in ["Início", "Todos os jogos"].into_iter().enumerate() {
            let current = HEADER[index] == self.screen;
            let font = if current { theme::strong(17.0) } else { theme::body(17.0) };
            let galley = painter.layout_no_wrap(label.into(), font, Color32::PLACEHOLDER);
            let rect = Rect::from_min_size(
                Pos2::new(x - 10.0, middle - 17.0),
                vec2(galley.size().x + 20.0, 34.0),
            );
            let response = ui.interact(rect, Id::unique(("topo", index)), Sense::CLICK);
            let color = if current || response.hovered() { theme::TEXT } else { theme::MUTED };
            painter.galley(Pos2::new(x, middle - galley.size().y / 2.0), galley.clone(), color);
            self.header_item(&painter, index, rect, 6, &response);
            x = rect.right() + 14.0;
        }

        // Da direita para a esquerda: perfil, engrenagem e busca.
        let right = screen.right() - MARGIN;
        for (index, offset) in [(4, 18.0), (3, 68.0), (SEARCH, 114.0)] {
            let center = Pos2::new(right - offset, middle);
            let rect = Rect::from_center_size(center, Vec2::splat(38.0));
            let response = ui.interact(rect, Id::unique(("topo", index)), Sense::CLICK);
            let current = index != SEARCH && HEADER[index] == self.screen;
            let color = if current || response.hovered() { theme::TEXT } else { theme::MUTED };
            match index {
                4 => theme::avatar(
                    &painter,
                    center,
                    18.0,
                    self.photo.as_ref().map(TextureHandle::id),
                    &self.store.profile.name,
                    self.store.profile.color,
                ),
                3 => theme::icon(&painter, center, 24.0, color, &Icon::Gear),
                _ => theme::icon(&painter, center, 23.0, color, &Icon::Search),
            }
            let response = response.on_hover_text(["Perfil", "Configurações", "Buscar"][4 - index]);
            self.header_item(&painter, index, rect.shrink(1.0), 19, &response);
        }
    }

    fn header_item(
        &mut self,
        painter: &egui::Painter,
        index: usize,
        rect: Rect,
        radius: u8,
        response: &egui::Response,
    ) {
        if self.header == Some(index) {
            theme::focus_ring(painter, rect, radius);
        }
        if response.clicked() {
            self.open_header(index);
        }
    }

    fn open_header(&mut self, index: usize) {
        self.screen = HEADER[index];
        self.header = None;
        self.search_focus = index == SEARCH;
        if index != SEARCH {
            self.search.clear();
        }
    }

    fn show_toast(&mut self, ui: &Ui) {
        let Some(toast) = &self.toast else { return };
        let left = toast.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            self.toast = None;
            return;
        }
        ui.ctx().request_repaint_after(Duration::from_millis(50).min(left));
        let mut painter = ui.painter().clone();
        painter.set_opacity((left.as_secs_f32() / 0.3).min(1.0));
        let screen = ui.ctx().content_rect();
        let width = (screen.width() - 80.0).min(620.0);
        let galley =
            theme::wrapped(&painter, &toast.text, theme::body(17.0), theme::TEXT, width, 4);
        let center = Pos2::new(screen.center().x, screen.bottom() - 40.0 - galley.size().y / 2.0);
        let rect = Rect::from_center_size(center, galley.size() + vec2(36.0, 22.0));
        painter.rect_filled(rect, CornerRadius::same(8), theme::RAISED);
        painter.galley(rect.min + vec2(18.0, 11.0), galley, theme::TEXT);
    }
}

fn square(image: &ColorImage) -> ColorImage {
    let [width, height] = image.resolution();
    let side = width.min(height);
    let (left, top) = ((width - side) / 2, (height - side) / 2);
    let pixels = (0..side * side)
        .map(|i| image.pixels()[(top + i / side) * width + left + i % side])
        .collect();
    ColorImage::new([side, side], pixels)
}

impl App {
    /// `open` pode ser uma ROM, para jogar logo, ou uma pasta de ROMs.
    pub fn new(ctx: &Context, open: Option<&Path>) -> io::Result<Self> {
        theme::install(ctx);
        // O zoom por Ctrl + e Ctrl - atrapalharia o jogo.
        ctx.options_mut(|options| options.zoom_with_keyboard = false);
        let mut store = Store::load()?;
        if let Some(folder) = open.filter(|path| path.is_dir()) {
            store.config.roms = Some(folder.canonicalize()?);
            store.save()?;
        }
        let keys = input::keys_from_names(&store.config.keys);
        let fullscreen = store.config.fullscreen;
        let mut shared = Shared {
            store,
            games: Vec::new(),
            art: HashMap::new(),
            covers: None,
            catalog: None,
            facts: HashMap::new(),
            texts: HashMap::new(),
            boxes: HashMap::new(),
            resumable: HashSet::new(),
            photo: None,
            picture: Picture::default(),
            input: Input::new(),
            keys,
            search: String::new(),
            search_focus: false,
            header: None,
            screen: Screen::Home,
            previous: Screen::Home,
            current: 0,
            in_game: false,
            launch: open
                .filter(|path| !path.is_dir())
                .map(|path| Launch { path: path.into(), resume: None }),
            toast: None,
        };
        shared.open_library(ctx);
        shared.update_resumable();
        shared.load_photo(ctx);
        Ok(Self {
            shared,
            home: Home::default(),
            details: DetailsScreen::default(),
            options: Options::default(),
            menu: None,
            player: None,
            fullscreen,
        })
    }

    fn collect_covers(&mut self, ctx: &Context) {
        let Some(covers) = &self.shared.covers else { return };
        for cover in covers.finished() {
            let texture = cover
                .image
                .map(|image| ctx.load_texture(&cover.key, image, TextureOptions::LINEAR));
            self.shared
                .art
                .insert(cover.key, Art { texture, custom: cover.custom, details: cover.details });
        }
    }

    /// O que roda em segundo plano dá a vez ao jogo.
    fn pause_background(&self, paused: bool) {
        if let Some(covers) = &self.shared.covers {
            covers.pause(paused);
        }
        if let Some(catalog) = &self.shared.catalog {
            catalog.pause(paused);
        }
    }

    fn launch(&mut self, launch: &Launch, ctx: &Context) {
        self.home.stop_preview();
        self.pause_background(true);
        self.shared.input.wait_release();
        let config = &self.shared.store.config;
        let volume = if config.sound { config.volume } else { 0.0 };
        self.shared.picture.clear();
        let session = Session::play(&launch.path, volume, launch.resume, config.resume, ctx);
        self.player = Some(Player::new(&launch.path, session));
        self.shared.screen = Screen::Player;
        self.shared.in_game = true;
        self.shared.header = None;
    }

    fn close_player(&mut self) {
        self.shared.picture.clear();
        self.player = None; // Espera o save e o estado serem gravados
        self.pause_background(false);
        self.shared.in_game = false;
        self.shared.save();
        self.shared.update_resumable();
        self.home.go_to_top();
        self.details.refresh();
        self.shared.input.wait_release();
        self.shared.screen = Screen::Home;
    }

    /// Acompanha o tamanho da janela, para se ler do sofá em uma tela grande.
    fn adjust_zoom(&self, ctx: &Context) {
        let native = ctx.native_pixels_per_point().unwrap_or(1.0);
        let size = ctx.content_rect().size() * ctx.pixels_per_point() / native;
        let text = match self.shared.store.config.text_size {
            TextSize::Normal => 1.0,
            TextSize::Large => 1.15,
            TextSize::Larger => 1.3,
        };
        // Sempre sobra largura para as três capas e o topo.
        let limit = (size.x / 800.0).max(0.8);
        let zoom = ((size.y / 760.0).clamp(1.0, 2.5) * text).min(limit);
        let zoom = (zoom * 20.0).round() / 20.0;
        if (zoom - ctx.zoom_factor()).abs() > 0.01 {
            ctx.set_zoom_factor(zoom);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.adjust_zoom(&ctx);
        let area = ctx.content_rect();
        let ui = &mut ui.new_child(UiBuilder::new().max_rect(area));
        ui.set_clip_rect(area);
        ui.painter().rect_filled(area, CornerRadius::ZERO, theme::BACKGROUND);

        let focused = ctx.input(|i| i.focused);
        let playing = self.shared.screen == Screen::Player;
        // Em segundo plano, o controle não mexe nos menus.
        let gamepads = self.shared.store.config.gamepads && (focused || playing);
        self.shared.input.poll(gamepads);
        let typing = ctx.text_edit_focused();
        let mut nav = ctx.input(|i| self.shared.input.nav(i, typing || self.options.capturing()));

        if ctx.input(|i| i.key_pressed(Key::F11)) {
            self.shared.toggle_fullscreen();
        }
        if self.fullscreen != self.shared.store.config.fullscreen {
            self.fullscreen = self.shared.store.config.fullscreen;
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(self.fullscreen));
        }

        self.collect_covers(&ctx);
        self.shared.collect_news(&ctx);
        let before = self.shared.screen;
        // Com o menu aberto, a tela de baixo não recebe comandos.
        let mut menu_nav = Nav::default();
        if self.menu.is_some() {
            menu_nav = std::mem::take(&mut nav);
        } else if !playing
            && !typing
            && !self.shared.in_game
            && !self.options.capturing()
            && Menu::opens(nav, &self.shared)
        {
            self.menu = Some(Menu::default());
            nav = Nav::default();
        }
        match self.shared.screen {
            Screen::Player => {
                let open = self.player.as_mut().is_some_and(|p| p.show(ui, &mut self.shared, nav));
                if !open {
                    self.close_player();
                }
            }
            Screen::Home | Screen::All => {
                self.home.show(ui, &mut self.shared, &mut nav);
            }
            Screen::Details => {
                self.home.stop_preview();
                self.details.show(ui, &mut self.shared, nav);
            }
            Screen::Settings | Screen::Profile => {
                self.home.stop_preview();
                self.options.show(ui, &mut self.shared, &mut nav);
            }
        }
        if let Some(menu) = &mut self.menu
            && !menu.show(ui, &mut self.shared, menu_nav)
        {
            self.menu = None;
        }
        if before != self.shared.screen {
            self.options.reset();
            ctx.request_repaint();
        }
        if let Some(launch) = self.shared.launch.take() {
            self.launch(&launch, &ctx);
        }
        self.shared.show_toast(ui);
        // Os controles não avisam: é preciso olhar de tempos em tempos.
        let rest = if self.shared.input.has_gamepad() { 16 } else { 1000 };
        ctx.request_repaint_after(Duration::from_millis(rest));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.player = None;
        if let Err(error) = self.shared.store.save() {
            eprintln!("configurações: {error}");
        }
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }
}
