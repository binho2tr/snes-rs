//! O quadro do jogo na janela, com os filtros feitos na placa de vídeo.

use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui::{Color32, ColorImage, PaintCallback, Rect, TextureHandle, TextureOptions, Ui};
use eframe::egui::{Pos2, pos2};
use eframe::egui_glow::{CallbackFn, Painter, ShaderVersion};
use eframe::glow::{self, HasContext as _, PixelUnpackData};

use crate::video::{Look, Pixels, Signal};

/// Largura da imagem depois de passar por um sinal de TV: quatro amostras por
/// ponto.
const SIGNAL_WIDTH: i32 = 1024;

#[derive(Default)]
pub struct Picture {
    gpu: Arc<Mutex<Gpu>>,
    /// Último quadro, para o caso de a placa não aceitar os filtros.
    frame: Option<ColorImage>,
    plain: Option<TextureHandle>,
}

#[derive(Default)]
struct Gpu {
    /// Quadro ainda não enviado à placa.
    pending: Option<Frame>,
    ready: Option<Ready>,
    /// Os filtros não funcionam nesta placa.
    failed: bool,
    /// Muda a cada quadro novo: é o que anima o chuvisco.
    count: u32,
}

struct Frame {
    width: i32,
    height: i32,
    rgba: Vec<u8>,
}

struct Ready {
    signal: glow::Program,
    screen: glow::Program,
    vertices: glow::VertexArray,
    /// O quadro atual e o anterior.
    frames: [glow::Texture; 2],
    size: [(i32, i32); 2],
    /// Resultado do primeiro passo.
    target: glow::Texture,
    buffer: glow::Framebuffer,
    target_size: (i32, i32),
}

impl Picture {
    pub fn set_frame(&mut self, frame: ColorImage) {
        let mut gpu = self.gpu.lock().unwrap_or_else(PoisonError::into_inner);
        gpu.pending = Some(Frame::new(&frame));
        gpu.count = gpu.count.wrapping_add(1) % 4096;
        self.frame = Some(frame);
        self.plain = None;
    }

    /// Esquece o quadro, para o próximo jogo não começar com ele.
    pub fn clear(&mut self) {
        (self.frame, self.plain) = (None, None);
    }

    pub fn frame(&self) -> Option<&ColorImage> {
        self.frame.as_ref()
    }

    pub fn paint(&mut self, ui: &Ui, rect: Rect, look: Look) {
        let Some(frame) = &self.frame else { return };
        let failed = self.gpu.lock().unwrap_or_else(PoisonError::into_inner).failed;
        if failed {
            let texture = self.plain.get_or_insert_with(|| {
                ui.ctx().load_texture("jogo", frame.clone(), TextureOptions::NEAREST)
            });
            let all = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            ui.painter().image(texture.id(), rect, all, Color32::WHITE);
            return;
        }
        let gpu = Arc::clone(&self.gpu);
        let ctx = ui.ctx().clone();
        let callback = CallbackFn::new(move |info, painter| {
            let mut gpu = gpu.lock().unwrap_or_else(PoisonError::into_inner);
            // A área pode passar da janela, e `viewport_in_pixels` a cortaria.
            let pixels = |points: f32| (points * info.pixels_per_point).round() as i32;
            let (left, bottom) = (pixels(rect.left()), pixels(rect.bottom()));
            let width = (pixels(rect.right()) - left).max(1);
            let height = (bottom - pixels(rect.top())).max(1);
            let area = [left, info.screen_size_px[1] as i32 - bottom, width, height];
            if let Err(error) = gpu.paint(painter, area, look) {
                eprintln!("filtros de vídeo: {error}");
                gpu.failed = true;
                ctx.request_repaint();
            }
        });
        let visible = rect.intersect(ui.clip_rect());
        ui.painter().add(PaintCallback { rect: visible, callback: Arc::new(callback) });
    }
}

impl Frame {
    /// O console sempre entrega 512 pontos por linha. Fora da alta resolução eles
    /// vêm em pares iguais, e os filtros precisam dos 256 verdadeiros. As telas
    /// guardadas em disco podem ter também as linhas em dobro.
    fn new(image: &ColorImage) -> Self {
        let [width, height] = image.resolution();
        let pixels = image.pixels();
        let wide = width == 512 && pixels.as_chunks::<2>().0.iter().all(|[a, b]| a == b);
        let tall = height > 240
            && height.is_multiple_of(2)
            && pixels.chunks_exact(width * 2).all(|pair| pair[..width] == pair[width..]);
        let (across, down) = (1 + usize::from(wide), 1 + usize::from(tall));
        let rgba = pixels
            .chunks_exact(width)
            .step_by(down)
            .flat_map(|line| line.iter().step_by(across))
            .flat_map(|pixel| pixel.to_array())
            .collect();
        Self { width: (width / across) as i32, height: (height / down) as i32, rgba }
    }
}

impl Gpu {
    fn paint(&mut self, painter: &Painter, area: [i32; 4], look: Look) -> Result<(), String> {
        let gl = painter.gl();
        // SAFETY: a thread é a do contexto OpenGL, que está ativo durante o
        // desenho, e todos os objetos usados foram criados nele.
        unsafe {
            if self.ready.is_none() {
                self.ready = Some(Ready::new(gl)?);
            }
            let Some(ready) = &mut self.ready else { return Ok(()) };
            if let Some(frame) = self.pending.take() {
                ready.upload(gl, &frame);
            }
            gl.disable(glow::BLEND);
            gl.bind_vertex_array(Some(ready.vertices));

            let (width, height) = ready.size[0];
            let mut source = (ready.frames[0], width, height);
            if look.signal != Signal::Rgb || look.blend > 0.0 {
                let out = if look.signal == Signal::Rgb { width } else { SIGNAL_WIDTH };
                ready.prepare_target(gl, out, height)?;
                gl.disable(glow::SCISSOR_TEST);
                gl.viewport(0, 0, out, height);
                let program = ready.signal;
                gl.use_program(Some(program));
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(ready.frames[1]));
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(ready.frames[0]));
                let set = |name: &str, values: &[f32]| set(gl, program, name, values);
                gl.uniform_1_i32(gl.get_uniform_location(program, "u_before").as_ref(), 1);
                set("u_flip", &[0.0]);
                set("u_size", &[width as f32, height as f32]);
                set("u_out", &[out as f32, height as f32]);
                // Metade de cada quadro é o máximo que faz sentido.
                let blend = if ready.size[0] == ready.size[1] { look.blend * 0.5 } else { 0.0 };
                set("u_blend", &[blend]);
                set("u_signal", &[look.signal as u8 as f32]);
                set("u_time", &[self.count as f32 * 0.37]);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                gl.bind_framebuffer(glow::FRAMEBUFFER, painter.intermediate_fbo());
                gl.enable(glow::SCISSOR_TEST);
                source = (ready.target, out, height);
            }

            let [left, bottom, out_width, out_height] = area;
            let (texture, width, height) = source;
            gl.viewport(left, bottom, out_width, out_height);
            let program = ready.screen;
            gl.use_program(Some(program));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            let set = |name: &str, values: &[f32]| set(gl, program, name, values);
            // Um sinal de TV já não tem pontos separados na horizontal.
            let pixels = match look.pixels {
                Pixels::Scale2x | Pixels::Xbr if look.signal != Signal::Rgb => Pixels::Smooth,
                pixels => pixels,
            };
            set("u_flip", &[1.0]);
            set("u_size", &[width as f32, height as f32]);
            set("u_cells", &[256.0, height as f32]);
            set("u_out", &[out_width as f32, out_height as f32]);
            set("u_corner", &[left as f32, bottom as f32]);
            set("u_pixels", &[pixels as u8 as f32]);
            set("u_mask", &[look.mask as u8 as f32]);
            set("u_scan", &[look.scanlines]);
            set("u_depth", &[look.depth]);
            set("u_curve", &[look.curve]);
            set("u_glow", &[look.glow]);
            set("u_image", &[look.brightness, look.contrast, look.saturation]);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_vertex_array(None);
            gl.use_program(None);
        }
        Ok(())
    }
}

impl Ready {
    unsafe fn new(gl: &glow::Context) -> Result<Self, String> {
        unsafe {
            let signal = build(gl, include_str!("../shaders/sinal.glsl"))?;
            let screen = build(gl, include_str!("../shaders/tela.glsl"))?;
            let vertices = gl.create_vertex_array()?;
            let corners = gl.create_buffer()?;
            gl.bind_vertex_array(Some(vertices));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(corners));
            let points = [-1.0_f32, -1.0, 3.0, -1.0, -1.0, 3.0].map(f32::to_ne_bytes);
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, points.as_flattened(), glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 0, 0);
            gl.bind_vertex_array(None);
            Ok(Self {
                signal,
                screen,
                vertices,
                frames: [texture(gl)?, texture(gl)?],
                size: [(0, 0); 2],
                target: texture(gl)?,
                buffer: gl.create_framebuffer()?,
                target_size: (0, 0),
            })
        }
    }

    /// Envia um quadro; o que era atual passa a ser o anterior.
    unsafe fn upload(&mut self, gl: &glow::Context, frame: &Frame) {
        self.frames.swap(0, 1);
        self.size.swap(0, 1);
        self.size[0] = (frame.width, frame.height);
        unsafe {
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.frames[0]));
            fill(gl, frame.width, frame.height, Some(&frame.rgba));
        }
    }

    /// Deixa como destino do desenho uma textura deste tamanho.
    unsafe fn prepare_target(
        &mut self,
        gl: &glow::Context,
        width: i32,
        height: i32,
    ) -> Result<(), String> {
        unsafe {
            if self.target_size != (width, height) {
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(self.target));
                fill(gl, width, height, None);
                self.target_size = (width, height);
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.buffer));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(self.target),
                0,
            );
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                return Err("a placa não aceita desenhar em textura".into());
            }
        }
        Ok(())
    }
}

/// Os objetos vivem até o fim do programa ou, na troca de jogo, até serem
/// reaproveitados: quem guarda a `Picture` é a janela.
unsafe fn texture(gl: &glow::Context) -> Result<glow::Texture, String> {
    unsafe {
        let texture = gl.create_texture()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        for (name, value) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
        }
        Ok(texture)
    }
}

unsafe fn fill(gl: &glow::Context, width: i32, height: i32, data: Option<&[u8]>) {
    unsafe {
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            width,
            height,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            PixelUnpackData::Slice(data),
        );
    }
}

unsafe fn set(gl: &glow::Context, program: glow::Program, name: &str, values: &[f32]) {
    unsafe {
        let place = gl.get_uniform_location(program, name);
        match *values {
            [x] => gl.uniform_1_f32(place.as_ref(), x),
            [x, y] => gl.uniform_2_f32(place.as_ref(), x, y),
            [x, y, z] => gl.uniform_3_f32(place.as_ref(), x, y, z),
            _ => {}
        }
    }
}

unsafe fn build(gl: &glow::Context, fragment: &str) -> Result<glow::Program, String> {
    let version = ShaderVersion::get(gl);
    // Os nomes que mudaram entre as versões da linguagem.
    let names = |vertex: bool| match (version.is_new_shader_interface(), vertex) {
        (false, true) => "#define ATTRIBUTE attribute\n#define VARYING varying\n",
        (false, false) => {
            "#define VARYING varying\n#define TEXTURE texture2D\n#define FRAGCOLOR gl_FragColor\n"
        }
        (true, true) => "#define ATTRIBUTE in\n#define VARYING out\n",
        (true, false) => {
            "#define VARYING in\n#define TEXTURE texture\n#define FRAGCOLOR o_color\n\
             out vec4 o_color;\n"
        }
    };
    let precision = if version.is_embedded() { "precision highp float;\n" } else { "" };
    unsafe {
        let program = gl.create_program()?;
        let vertex = include_str!("../shaders/vertice.glsl");
        for (kind, source) in [(glow::VERTEX_SHADER, vertex), (glow::FRAGMENT_SHADER, fragment)] {
            let shader = gl.create_shader(kind)?;
            let names = names(kind == glow::VERTEX_SHADER);
            let start = version.version_declaration();
            gl.shader_source(shader, &format!("{start}{precision}{names}{source}"));
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
            gl.delete_shader(shader); // Só some quando o programa sumir
        }
        gl.bind_attrib_location(program, 0, "a_pos");
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        Ok(program)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_dots_are_dropped() {
        let color = |x: usize, y: usize| Color32::from_rgb((x / 2) as u8, (y / 2) as u8, 0);
        let image = |change: bool| {
            let mut pixels: Vec<_> = (0..512 * 448).map(|i| color(i % 512, i / 512)).collect();
            if change {
                pixels[1] = Color32::WHITE;
            }
            ColorImage::new([512, 448], pixels)
        };
        let frame = Frame::new(&image(false));
        assert_eq!((frame.width, frame.height), (256, 224));
        assert_eq!(frame.rgba[(3 * 256 + 5) * 4..][..4], [5, 3, 0, 255]);
        // Um ponto diferente basta para ser alta resolução.
        let frame = Frame::new(&image(true));
        assert_eq!((frame.width, frame.height), (512, 448));
    }
}
