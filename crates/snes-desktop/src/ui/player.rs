//! O jogo na tela e o menu que se abre sobre ele.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{
    Align2, Color32, CornerRadius, CursorIcon, Id, Key, Rect, Sense, TextureOptions, Ui, Vec2,
    pos2, vec2,
};

use super::app::{MARGIN, Screen, Shared};
use super::options::Options;
use super::slots::{self, Outcome, Slots};
use super::theme;
use crate::input::Nav;
use crate::library;
use crate::session::{Command, Session};
use crate::states::Slot;
use crate::store::{self, Scale};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Resume,
    Save,
    Load,
    Restart,
    Fullscreen,
    Filters,
    Cover,
    Settings,
    Leave,
}

const MENU: [(Choice, &str); 9] = [
    (Choice::Resume, "Continuar"),
    (Choice::Save, "Guardar estado"),
    (Choice::Load, "Restaurar estado"),
    (Choice::Restart, "Reiniciar o jogo"),
    (Choice::Fullscreen, "Tela cheia"),
    (Choice::Filters, "Filtros de vídeo"),
    (Choice::Cover, "Usar esta tela como capa"),
    (Choice::Settings, "Configurações"),
    (Choice::Leave, "Sair do jogo"),
];

pub struct Player {
    rom: PathBuf,
    key: String,
    session: Session,
    menu: bool,
    /// Escolha do lugar de um estado, sobre o menu, e se é para guardar.
    slots: Option<(bool, Slots)>,
    /// Ajuste dos filtros, sobre o jogo.
    filters: Option<Options>,
    /// Há algum estado guardado deste jogo?
    has_state: bool,
    /// Contagem de estados guardados já levada em conta.
    saves: u32,
    /// Pausa simples, pela tecla P.
    paused: bool,
    fast: bool,
    selected: usize,
    volume: f32,
    ticked: Instant,
    pointer_moved: Instant,
}

impl Player {
    pub fn new(rom: &Path, session: Session) -> Self {
        let now = Instant::now();
        let key = rom.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        Self {
            rom: rom.into(),
            has_state: slots::any(&key),
            key,
            session,
            menu: false,
            slots: None,
            filters: None,
            saves: 0,
            paused: false,
            fast: false,
            selected: 0,
            volume: -1.0,
            ticked: now,
            pointer_moved: now,
        }
    }

    /// Devolve `false` quando é hora de voltar à biblioteca.
    pub fn show(&mut self, ui: &mut Ui, shared: &mut Shared, nav: Nav) -> bool {
        let status = self.session.status();
        if self.session.stopped() {
            let reason = status.failure.unwrap_or_else(|| "o jogo parou de repente".into());
            let name = self.rom.file_name().unwrap_or_default().to_string_lossy();
            shared.toast(format!("{name}: {reason}"));
            return false;
        }
        if let Some(warning) = self.session.take_notice() {
            shared.toast(warning);
        }
        if self.saves != status.saves {
            self.saves = status.saves;
            self.has_state = true;
        }
        self.count_time(shared);

        let screen = ui.ctx().content_rect();
        ui.painter().rect_filled(screen, CornerRadius::ZERO, Color32::BLACK);
        let mut open = true;
        let pressed = |key| ui.input(|i| i.key_pressed(key));
        let opening = nav.menu && !self.menu;
        if opening {
            (self.menu, self.selected) = (true, 0);
            self.update_pause(shared);
        }
        if pressed(Key::F5) {
            self.session.send(Command::Save(Slot::Quick));
            self.close_menu(shared);
        }
        if pressed(Key::F8) {
            self.session.send(Command::Load(Slot::Quick));
            self.close_menu(shared);
        }
        if pressed(Key::F9) {
            self.session.send(Command::Reset);
            self.close_menu(shared);
        }
        if pressed(Key::P) && !self.menu {
            self.paused = !self.paused;
            self.update_pause(shared);
        }
        let fast = ui.input(|i| i.key_down(Key::Tab));
        if fast != self.fast {
            self.fast = fast;
            self.session.send(Command::Fast(fast));
        }
        let config = &shared.store.config;
        let volume = if config.sound { config.volume } else { 0.0 };
        if self.volume != volume {
            self.volume = volume;
            self.session.send(Command::Volume(self.volume));
        }

        let buttons = if self.menu {
            0
        } else {
            let keys = &shared.keys;
            let input = &mut shared.input;
            ui.input(|i| if i.focused { input.buttons(i, keys) } else { 0 })
        };
        self.session.set_buttons(buttons);

        self.show_picture(ui, shared, screen);
        if shared.store.config.show_fps && !self.menu {
            let text = if status.silent {
                format!("{:.0} fps, sem som", status.fps)
            } else {
                format!("{:.0} fps", status.fps)
            };
            let corner = screen.right_top() + vec2(-14.0, 10.0);
            let font = theme::strong(16.0);
            let below = corner + vec2(1.0, 1.0);
            ui.painter().text(below, Align2::RIGHT_TOP, &text, font.clone(), Color32::BLACK);
            ui.painter().text(corner, Align2::RIGHT_TOP, text, font, theme::TEXT);
        }
        if self.paused && !self.menu {
            let center = pos2(screen.center().x, screen.bottom() - 46.0);
            let rect = Rect::from_center_size(center, vec2(250.0, 40.0));
            ui.painter().rect_filled(rect, CornerRadius::same(6), Color32::from_black_alpha(200));
            let text = "Pausado. P continua";
            let font = theme::strong(17.0);
            ui.painter().text(center, Align2::CENTER_CENTER, text, font, theme::TEXT);
        }
        if self.menu {
            open = self.show_menu(ui, shared, if opening { Nav::default() } else { nav });
        }

        // O cursor some com o mouse parado.
        if ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
            self.pointer_moved = Instant::now();
        }
        if !self.menu && self.pointer_moved.elapsed() > Duration::from_secs(2) {
            ui.ctx().set_cursor_icon(CursorIcon::None);
        }
        open
    }

    fn count_time(&mut self, shared: &mut Shared) {
        let elapsed = self.ticked.elapsed();
        self.ticked = Instant::now();
        let record = shared.store.games.entry(self.key.clone()).or_default();
        record.last_played = store::now();
        if !self.menu && !self.paused {
            record.seconds += elapsed.as_secs_f64().min(1.0);
        }
    }

    fn update_pause(&mut self, shared: &mut Shared) {
        let paused = self.menu || self.paused;
        self.session.send(Command::Pause(paused));
        if !paused {
            shared.input.wait_release();
        }
    }

    fn close_menu(&mut self, shared: &mut Shared) {
        (self.slots, self.filters) = (None, None);
        if self.menu || self.paused {
            (self.menu, self.paused) = (false, false);
            self.update_pause(shared);
        }
    }

    /// Executa um item do menu. Devolve `false` para sair do jogo.
    fn choose(&mut self, ui: &Ui, choice: Choice, shared: &mut Shared) -> bool {
        match choice {
            Choice::Resume => self.close_menu(shared),
            Choice::Save | Choice::Load => {
                let saving = choice == Choice::Save;
                self.slots = Some((saving, Slots::new(ui.ctx(), &self.key, saving)));
            }
            Choice::Restart => {
                self.session.send(Command::Reset);
                self.close_menu(shared);
            }
            Choice::Cover => {
                self.use_as_cover(ui, shared);
                self.close_menu(shared);
            }
            // Continua no menu, para se ver o resultado.
            Choice::Fullscreen => shared.toggle_fullscreen(),
            Choice::Filters => self.filters = Some(Options::default()),
            Choice::Settings => shared.screen = Screen::Settings,
            Choice::Leave => return false,
        }
        true
    }

    fn use_as_cover(&self, ui: &Ui, shared: &mut Shared) {
        let Some(frame) = shared.picture.frame() else { return };
        match library::set_custom_cover(&self.key, frame) {
            Ok(image) => {
                let texture = ui.ctx().load_texture(&self.key, image, TextureOptions::LINEAR);
                if let Some(art) = shared.art.get_mut(&self.key) {
                    (art.texture, art.custom) = (Some(texture), true);
                }
                shared.toast("Capa trocada");
            }
            Err(error) => shared.toast(format!("Não consegui trocar a capa: {error}")),
        }
    }

    fn show_picture(&mut self, ui: &Ui, shared: &mut Shared, screen: Rect) {
        if let Some(frame) = self.session.take_frame() {
            shared.picture.set_frame(frame);
        }
        let Some(frame) = shared.picture.frame() else { return };
        let config = &shared.store.config;
        let lines = frame.resolution()[1];
        let lines = if lines > 240 { lines / 2 } else { lines } as f32;
        let fitted = |height: f32| vec2(height * 4.0 / 3.0, height);
        let size = match config.scale {
            Scale::Stretch => screen.size(),
            Scale::Tv => fitted(screen.height().min(screen.width() * 0.75)),
            Scale::Whole => {
                // Conta em pixels da tela, que podem não ser os da interface.
                let density = ui.ctx().pixels_per_point();
                let room = screen.height().min(screen.width() * 0.75) * density;
                fitted((room / lines).floor().max(1.0) * lines / density)
            }
        };
        let mut rect = Rect::from_center_size(screen.center(), size);
        if self.filters.is_some() {
            // Abre espaço para os ajustes, sem mudar o tamanho da imagem.
            rect = rect.translate(vec2(screen.right() - rect.right(), 0.0));
        }
        let look = config.look();
        shared.picture.paint(ui, rect, look);
    }

    fn show_menu(&mut self, ui: &mut Ui, shared: &mut Shared, nav: Nav) -> bool {
        if let Some((saving, slots)) = &mut self.slots {
            match slots.show(ui, nav) {
                Outcome::Waiting => {}
                Outcome::Closed => self.slots = None,
                Outcome::Chosen(slot) => {
                    let command = if *saving { Command::Save(slot) } else { Command::Load(slot) };
                    self.session.send(command);
                    self.close_menu(shared);
                }
            }
            return true;
        }
        if let Some(filters) = &mut self.filters {
            if !filters.show_filters(ui, shared, nav) {
                self.filters = None;
            }
            return true;
        }
        let screen = ui.ctx().content_rect();
        let painter = ui.painter().clone();
        painter.rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(130));
        let dark = Color32::from_black_alpha(235);
        let side = Rect::from_min_size(screen.min, vec2(screen.width() * 0.75, screen.height()));
        let clear = Color32::TRANSPARENT;
        theme::gradient(&painter, side, [dark, clear, dark, clear]);

        if nav.back || nav.menu {
            return self.choose(ui, Choice::Resume, shared);
        }
        let has_state = self.has_state;
        let allowed = |i: usize| MENU[i].0 != Choice::Load || has_state;
        if nav.up {
            self.selected = (0..self.selected).rev().find(|&i| allowed(i)).unwrap_or(self.selected);
        }
        if nav.down {
            let next = (self.selected + 1..MENU.len()).find(|&i| allowed(i));
            self.selected = next.unwrap_or(self.selected);
        }
        let mut chosen = nav.accept.then_some(self.selected);

        let left = screen.left() + MARGIN;
        let game = shared.games.iter().find(|game| game.path == self.rom);
        let name = game.map_or(self.key.as_str(), |game| &game.title);
        let width = (screen.width() * 0.6).min(640.0);
        let title = theme::wrapped(&painter, name, theme::title(48.0), theme::TEXT, width, 2);
        // Em janelas baixas, os itens se aproximam.
        let room = screen.height() - title.size().y - 26.0 - 100.0;
        let row = (room / MENU.len() as f32).clamp(34.0, 50.0);
        let height = title.size().y + 26.0 + row * MENU.len() as f32;
        let mut y = screen.center().y - height / 2.0;
        let space = title.size().y + 26.0;
        painter.galley(pos2(left, y), title, theme::TEXT);
        y += space;
        for (i, (choice, label)) in MENU.into_iter().enumerate() {
            let rect = Rect::from_min_size(pos2(left - 16.0, y), vec2(340.0, row - 4.0));
            let response = ui.interact(rect, Id::unique(("menu", i)), Sense::CLICK);
            if response.hovered() && allowed(i) && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
                self.selected = i;
            }
            if response.clicked() && allowed(i) {
                chosen = Some(i);
            }
            let selected = self.selected == i;
            if selected {
                painter.rect_filled(rect, CornerRadius::same(6), theme::TEXT);
            }
            let color = match (selected, allowed(i)) {
                (true, _) => theme::BACKGROUND,
                (_, true) => theme::TEXT,
                _ => theme::MUTED.gamma_multiply(0.6),
            };
            let point = pos2(left, rect.center().y);
            let fullscreen = shared.store.config.fullscreen;
            let label = match choice {
                Choice::Fullscreen if fullscreen => "Sair da tela cheia",
                _ => label,
            };
            painter.text(point, Align2::LEFT_CENTER, label, theme::strong(20.0), color);
            y += row;
        }
        let hint = "Sem abrir o menu: F5 guarda, F8 restaura e F11 troca a tela cheia";
        let point = pos2(left, screen.bottom() - 30.0);
        painter.text(point, Align2::LEFT_CENTER, hint, theme::body(15.5), theme::MUTED);
        chosen.is_none_or(|choice| self.choose(ui, MENU[choice].0, shared))
    }
}
