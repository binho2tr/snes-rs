//! Menu do emulador fora do jogo: L3 e R3 juntos ou, na tela inicial, Esc.

use eframe::egui::{
    Align2, Color32, CornerRadius, Id, Rect, Sense, Ui, Vec2, ViewportCommand, pos2, vec2,
};

use super::app::{Screen, Shared};
use super::theme;
use crate::input::Nav;

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Back,
    Settings,
    Fullscreen,
    Quit,
}

const ITEMS: [(Choice, &str); 4] = [
    (Choice::Back, "Voltar"),
    (Choice::Settings, "Configurações"),
    (Choice::Fullscreen, "Tela cheia"),
    (Choice::Quit, "Fechar o emulador"),
];

const ROW: f32 = 50.0;

#[derive(Default)]
pub struct Menu {
    selected: usize,
}

impl Menu {
    /// Este comando abre o menu? O Esc só na tela inicial, porque nas outras
    /// ele volta.
    pub fn opens(nav: Nav, shared: &Shared) -> bool {
        let escape = nav.back;
        nav.menu && (!escape || shared.screen == Screen::Home && shared.header.is_none())
    }

    /// Devolve `false` ao fechar.
    pub fn show(&mut self, ui: &Ui, shared: &mut Shared, nav: Nav) -> bool {
        if nav.back || nav.menu {
            return false;
        }
        if nav.up {
            self.selected = self.selected.saturating_sub(1);
        }
        if nav.down {
            self.selected = (self.selected + 1).min(ITEMS.len() - 1);
        }
        let mut chosen = nav.accept.then_some(self.selected);

        let screen = ui.ctx().content_rect();
        let painter = ui.painter();
        // Cobre a tela de baixo também para o mouse; clicar fora fecha.
        let outside = ui.interact(screen, Id::unique("fora do menu"), Sense::CLICK);
        painter.rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(190));
        let size = vec2(380.0, 96.0 + ROW * ITEMS.len() as f32);
        let card = Rect::from_center_size(screen.center(), size);
        ui.interact(card, Id::unique("menu do emulador"), Sense::CLICK);
        painter.rect_filled(card, CornerRadius::same(12), theme::SURFACE);
        let point = card.min + vec2(34.0, 24.0);
        painter.text(point, Align2::LEFT_TOP, "Menu", theme::title(30.0), theme::TEXT);

        for (index, (choice, label)) in ITEMS.into_iter().enumerate() {
            let corner = card.min + vec2(18.0, 76.0 + index as f32 * ROW);
            let rect = Rect::from_min_size(corner, vec2(card.width() - 36.0, ROW - 4.0));
            let response = ui.interact(rect, Id::unique(("menu inicial", index)), Sense::CLICK);
            if response.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
                self.selected = index;
            }
            if response.clicked() {
                chosen = Some(index);
            }
            let selected = self.selected == index;
            if selected {
                painter.rect_filled(rect, CornerRadius::same(6), theme::TEXT);
            }
            let color = if selected { theme::BACKGROUND } else { theme::TEXT };
            let label = match choice {
                Choice::Fullscreen if shared.store.config.fullscreen => "Sair da tela cheia",
                _ => label,
            };
            let point = pos2(rect.left() + 16.0, rect.center().y);
            painter.text(point, Align2::LEFT_CENTER, label, theme::strong(20.0), color);
        }

        match chosen.map(|index| ITEMS[index].0) {
            Some(Choice::Back) => return false,
            Some(Choice::Settings) => {
                (shared.screen, shared.header) = (Screen::Settings, None);
                return false;
            }
            // Continua aberto, para se ver o resultado.
            Some(Choice::Fullscreen) => shared.toggle_fullscreen(),
            Some(Choice::Quit) => ui.ctx().send_viewport_cmd(ViewportCommand::Close),
            None => {}
        }
        !outside.clicked()
    }
}
