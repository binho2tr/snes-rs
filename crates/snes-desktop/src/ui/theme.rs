//! Cores, fontes, ícones e desenhos comuns às telas.

use std::sync::Arc;

use eframe::egui::{
    Align2, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Galley,
    Mesh, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, TextureId, Vec2,
    epaint::RectShape,
    pos2,
    text::{LayoutJob, TextFormat},
    vec2,
};

pub const BACKGROUND: Color32 = Color32::from_rgb(0x12, 0x12, 0x14);
pub const SURFACE: Color32 = Color32::from_rgb(0x23, 0x23, 0x27);
pub const RAISED: Color32 = Color32::from_rgb(0x36, 0x36, 0x3c);
pub const TEXT: Color32 = Color32::from_rgb(0xf4, 0xf4, 0xf2);
pub const MUTED: Color32 = Color32::from_rgb(0xb6, 0xb6, 0xbc);
pub const ACCENT: Color32 = Color32::from_rgb(0xe0, 0x2f, 0x3a);

/// Fundo dos avatares sem foto.
pub const AVATARS: [Color32; 6] = [
    Color32::from_rgb(0xe0, 0x2f, 0x3a),
    Color32::from_rgb(0x2f, 0x7d, 0xd8),
    Color32::from_rgb(0x2e, 0x9e, 0x5b),
    Color32::from_rgb(0xe0, 0xa0, 0x1f),
    Color32::from_rgb(0x84, 0x62, 0xc9),
    Color32::from_rgb(0xd6, 0x5f, 0x9a),
];

const BODY: &str = "texto";
const TITLE: &str = "título";
const STRONG: &str = "forte";

pub fn install(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let files: [(&str, &[u8]); 3] = [
        (BODY, include_bytes!("../../assets/Figtree-Medium.ttf")),
        (STRONG, include_bytes!("../../assets/Figtree-Bold.ttf")),
        (TITLE, include_bytes!("../../assets/Figtree-ExtraBold.ttf")),
    ];
    // As de fábrica ficam de reserva para os símbolos que a Figtree não tem.
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (name, data) in files {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(data)));
        let mut family = vec![name.to_owned()];
        family.extend(fallback.iter().cloned());
        let key =
            if name == BODY { FontFamily::Proportional } else { FontFamily::Name(name.into()) };
        fonts.families.insert(key, family);
    }
    ctx.set_fonts(fonts);
}

pub fn body(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(STRONG.into()))
}

pub fn title(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(TITLE.into()))
}

/// Texto quebrado em até `rows` linhas, com reticências no fim.
pub fn wrapped(
    painter: &Painter,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
    rows: usize,
) -> Arc<Galley> {
    let mut job = LayoutJob::simple(text.into(), font, color, width);
    job.wrap.max_rows = rows;
    painter.layout_job(job)
}

/// Texto corrido, com linhas mais espaçadas para ler com conforto.
pub fn paragraph(
    painter: &Painter,
    text: &str,
    size: f32,
    color: Color32,
    width: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    let format =
        TextFormat { line_height: Some(size * 1.5), ..TextFormat::simple(body(size), color) };
    job.append(text, 0.0, format);
    painter.layout_job(job)
}

/// Retângulo com uma cor em cada canto: esquerda/direita em cima, depois embaixo.
pub fn gradient(painter: &Painter, rect: Rect, colors: [Color32; 4]) {
    let mut mesh = Mesh::default();
    let corners = [rect.left_top(), rect.right_top(), rect.left_bottom(), rect.right_bottom()];
    for (corner, color) in corners.into_iter().zip(colors) {
        mesh.colored_vertex(corner, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(Shape::mesh(mesh));
}

/// Parte da textura que preenche `target` sem distorcer uma imagem de
/// proporção `aspect`. `anchor` vai de 0 (topo) a 1 (base).
pub fn cover_uv(target: Rect, aspect: f32, anchor: f32) -> Rect {
    let wanted = target.aspect_ratio();
    let size =
        if wanted > aspect { vec2(1.0, aspect / wanted) } else { vec2(wanted / aspect, 1.0) };
    let start = pos2((1.0 - size.x) / 2.0, (1.0 - size.y) * anchor);
    Rect::from_min_size(start, size)
}

pub fn image(painter: &Painter, rect: Rect, radius: u8, texture: TextureId, uv: Rect) {
    let shape = RectShape::filled(rect, CornerRadius::same(radius), Color32::WHITE);
    painter.add(shape.with_texture(texture, uv));
}

/// Contorno do que está selecionado.
pub fn focus_ring(painter: &Painter, rect: Rect, radius: u8) {
    let stroke = Stroke::new(2.5, TEXT);
    painter.rect_stroke(rect, CornerRadius::same(radius), stroke, StrokeKind::Outside);
}

/// Avatar redondo: a foto ou a inicial do nome.
pub fn avatar(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    photo: Option<TextureId>,
    name: &str,
    color: usize,
) {
    let rect = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
    if let Some(photo) = photo {
        image(
            painter,
            rect,
            radius.min(255.0) as u8,
            photo,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
        );
        return;
    }
    painter.circle_filled(center, radius, AVATARS[color % AVATARS.len()]);
    let initial = name.trim().chars().next().unwrap_or('?').to_uppercase().to_string();
    painter.text(center, Align2::CENTER_CENTER, initial, strong(radius * 1.05), Color32::WHITE);
}

pub enum Icon {
    Search,
    Gear,
    Play,
    Plus,
    Check,
    Back,
    Forward,
    Info,
    Restart,
    Stack,
}

pub fn icon(painter: &Painter, center: Pos2, size: f32, color: Color32, icon: &Icon) {
    let stroke = Stroke::new(size * 0.11, color);
    let at = |x: f32, y: f32| center + vec2(x, y) * size;
    match icon {
        Icon::Search => {
            painter.circle_stroke(at(-0.1, -0.1), size * 0.32, stroke);
            painter.line_segment([at(0.14, 0.14), at(0.44, 0.44)], stroke);
        }
        Icon::Gear => {
            for tooth in 0..8 {
                let direction = Vec2::angled(tooth as f32 * std::f32::consts::TAU / 8.0);
                let ends = [center + direction * size * 0.3, center + direction * size * 0.48];
                painter.line_segment(ends, Stroke::new(size * 0.19, color));
            }
            painter.circle_stroke(center, size * 0.27, Stroke::new(size * 0.18, color));
        }
        Icon::Play => {
            let points = vec![at(-0.3, -0.42), at(0.45, 0.0), at(-0.3, 0.42)];
            painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
        }
        Icon::Plus => {
            painter.line_segment([at(-0.4, 0.0), at(0.4, 0.0)], stroke);
            painter.line_segment([at(0.0, -0.4), at(0.0, 0.4)], stroke);
        }
        Icon::Check => {
            painter.line(vec![at(-0.4, 0.02), at(-0.12, 0.3), at(0.42, -0.3)], stroke);
        }
        Icon::Back => {
            painter.line(vec![at(0.18, -0.38), at(-0.2, 0.0), at(0.18, 0.38)], stroke);
        }
        Icon::Info => {
            painter.circle_stroke(center, size * 0.44, stroke);
            painter.line_segment([at(0.0, -0.04), at(0.0, 0.24)], stroke);
            painter.circle_filled(at(0.0, -0.22), size * 0.075, color);
        }
        Icon::Restart => {
            // Três quartos de volta e a ponta da seta.
            let arc = |i: usize| center + Vec2::angled(-0.9 + i as f32 * 0.3) * size * 0.36;
            painter.line((0..=17).map(arc).collect(), stroke);
            let tip = arc(0);
            painter.line(
                vec![tip + vec2(-0.26, 0.0) * size, tip, tip + vec2(0.0, -0.26) * size],
                stroke,
            );
        }
        Icon::Stack => {
            let rect = Rect::from_center_size(at(-0.07, 0.07), Vec2::splat(size * 0.6));
            painter.rect_stroke(rect, CornerRadius::same(2), stroke, StrokeKind::Middle);
            painter.line(vec![at(-0.17, -0.42), at(0.42, -0.42), at(0.42, 0.17)], stroke);
        }
        Icon::Forward => {
            painter.line(vec![at(-0.18, -0.38), at(0.2, 0.0), at(-0.18, 0.38)], stroke);
        }
    }
}
