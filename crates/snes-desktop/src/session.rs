//! O jogo em uma thread própria: um engasgo da interface não o atrasa.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use eframe::egui::{Color32, ColorImage, Context};
use snes_core::ppu::{WIDTH, to_rgb};
use snes_core::{Cartridge, Console, Region};

use crate::audio::Audio;
use crate::pacer::Pacer;
use crate::save::SaveFile;
use crate::states::{self, Slot};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub enum Command {
    Pause(bool),
    Fast(bool),
    Volume(f32),
    Save(Slot),
    Load(Slot),
    Reset,
}

/// O que a thread do jogo conta para a interface.
#[derive(Default)]
struct Shared {
    /// Quadro ainda não mostrado.
    frame: Mutex<Option<ColorImage>>,
    buttons: AtomicU16,
    status: Mutex<Status>,
}

#[derive(Clone, Default)]
pub struct Status {
    pub fps: f64,
    pub silent: bool,
    /// Quantas vezes um estado foi guardado, para a interface se atualizar.
    pub saves: u32,
    /// O jogo não abriu ou parou.
    pub failure: Option<String>,
    /// Aviso a mostrar; o jogo segue.
    pub notice: Option<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Um jogo em andamento. Ao ser descartado, grava o save e termina.
pub struct Session {
    commands: Option<Sender<Command>>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Session {
    /// `resume` é o estado de onde começar; `keep` guarda um ao sair.
    pub fn play(rom: &Path, volume: f32, resume: Option<Slot>, keep: bool, ctx: &Context) -> Self {
        Self::start(rom, ctx, move |rom, commands, shared, ctx| {
            play(rom, volume, resume, keep, commands, shared, ctx)
        })
    }

    /// Demonstração muda, a partir de um certo quadro da abertura.
    pub fn preview(rom: &Path, skip: u32, ctx: &Context) -> Self {
        Self::start(rom, ctx, move |rom, commands, shared, ctx| {
            preview(rom, skip, commands, shared, ctx)
        })
    }

    fn start(
        rom: &Path,
        ctx: &Context,
        run: impl FnOnce(&Path, &Receiver<Command>, &Shared, &Context) -> Result<()> + Send + 'static,
    ) -> Self {
        let shared = Arc::<Shared>::default();
        let (sender, receiver) = channel();
        let (rom, ctx, copy) = (PathBuf::from(rom), ctx.clone(), Arc::clone(&shared));
        let thread = thread::spawn(move || {
            if let Err(error) = run(&rom, &receiver, &copy, &ctx) {
                lock(&copy.status).failure = Some(error.to_string());
            }
            ctx.request_repaint();
        });
        Self { commands: Some(sender), shared, thread: Some(thread) }
    }

    pub fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            _ = commands.send(command); // Se já terminou, o motivo está no status
        }
    }

    pub fn set_buttons(&self, buttons: u16) {
        self.shared.buttons.store(buttons, Ordering::Relaxed);
    }

    pub fn take_frame(&self) -> Option<ColorImage> {
        lock(&self.shared.frame).take()
    }

    pub fn status(&self) -> Status {
        lock(&self.shared.status).clone()
    }

    /// Aviso ainda não mostrado.
    pub fn take_notice(&self) -> Option<String> {
        lock(&self.shared.status).notice.take()
    }

    /// A thread acabou sem que a interface pedisse?
    pub fn stopped(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.commands = None; // É o pedido para terminar
        if let Some(thread) = self.thread.take() {
            _ = thread.join();
        }
    }
}

/// Imagem atual do console.
pub fn picture(console: &Console) -> ColorImage {
    let ppu = &console.system.ppu;
    let color = |&color| {
        let [r, g, b] = to_rgb(color);
        Color32::from_rgb(r, g, b)
    };
    ColorImage::new([WIDTH, ppu.height()], ppu.frame().iter().map(color).collect())
}

/// Até um minuto de jogo é só uma espiada.
const GLANCE: u32 = 60 * 60;

fn refresh_rate(region: Region) -> f64 {
    match region {
        Region::Ntsc => 60.0988,
        Region::Pal => 50.0070,
    }
}

fn play(
    rom: &Path,
    mut volume: f32,
    resume: Option<Slot>,
    keep: bool,
    commands: &Receiver<Command>,
    shared: &Shared,
    ctx: &Context,
) -> Result<()> {
    let mut cart = Cartridge::load(&rom_file::read(rom)?)?;
    let mut save = SaveFile::open(rom, cart.sram_mut())?;
    let mut pacer = Pacer::new(refresh_rate(cart.header.region));
    let mut console = Console::new(cart);
    let game = rom.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let notify = |text: String| lock(&shared.status).notice = Some(text);
    let store = |console: &Console, slot| {
        states::save(&game, slot, &console.save_state(), &picture(console))
    };
    let restore = |console: &mut Console, save: &SaveFile, slot| -> Result<()> {
        let state = states::load(&game, slot)?;
        save.back_up(console.system.cart.sram())?;
        Ok(console.load_state(&state)?)
    };
    if let Some(slot) = resume
        && let Err(error) = restore(&mut console, &save, slot)
    {
        notify(format!("Não deu para continuar de onde parou: {error}. O jogo começou do início"));
    }
    // Sem placa de som o jogo roda mudo.
    let mut audio = Audio::open().inspect_err(|error| eprintln!("som: {error}")).ok();
    lock(&shared.status).silent = audio.is_none();
    let (mut paused, mut fast) = (false, false);
    // Espiar o começo de um jogo não apaga o ponto em que ele tinha parado.
    let mut glance = resume.is_none() && states::saved_at(&game, Slot::Auto).is_some();
    let mut frames = 0;

    loop {
        // Parado, dorme até a próxima ordem.
        let command = if paused {
            commands.recv().map_err(|_| TryRecvError::Disconnected)
        } else {
            commands.try_recv()
        };
        match command {
            Ok(command) => {
                match command {
                    Command::Pause(value) => {
                        paused = value;
                        if paused {
                            report(shared, save.flush(console.system.cart.sram()));
                        } else {
                            pacer.restart();
                        }
                    }
                    Command::Fast(value) => fast = value,
                    Command::Volume(value) => volume = value,
                    Command::Save(slot) => {
                        match store(&console, slot) {
                            Ok(()) => {
                                notify(format!("Estado guardado em “{}”", slot.name()));
                                lock(&shared.status).saves += 1;
                            }
                            Err(error) => notify(format!("Não consegui guardar o estado: {error}")),
                        }
                        ctx.request_repaint();
                        pacer.restart();
                    }
                    Command::Load(slot) => {
                        match restore(&mut console, &save, slot) {
                            Ok(()) => {
                                glance = false;
                                notify(format!("Estado “{}” restaurado", slot.name()));
                            }
                            Err(error) => notify(format!("Não consegui restaurar: {error}")),
                        }
                        ctx.request_repaint();
                        pacer.restart();
                    }
                    Command::Reset => console = Console::new(console.system.cart.clone()),
                }
                continue;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => break,
        }

        // Acelerado, mostra um quadro a cada quatro, sem esperar.
        for _ in 0..if fast { 4 } else { 1 } {
            console.system.set_pad(0, shared.buttons.load(Ordering::Relaxed));
            console.run_frame();
            frames += 1;
            let samples = console.system.apu.take_samples();
            if let Some(audio) = &mut audio {
                audio.push(&samples, volume);
            }
        }
        *lock(&shared.frame) = Some(picture(&console));
        ctx.request_repaint();
        report(shared, save.update(console.system.cart.sram()));
        if let Some(fps) = pacer.measured_fps() {
            lock(&shared.status).fps = fps * if fast { 4.0 } else { 1.0 };
        }
        if !fast {
            pacer.wait();
        }
    }
    save.flush(console.system.cart.sram())?;
    if glance && frames < GLANCE {
        return Ok(());
    }
    if keep {
        store(&console, Slot::Auto)?;
    } else {
        // Ficou para trás do save: continuar dele perderia o progresso.
        states::remove(&game, Slot::Auto)?;
    }
    Ok(())
}

fn report(shared: &Shared, saved: std::io::Result<()>) {
    if let Err(error) = saved {
        lock(&shared.status).notice = Some(format!("Não consegui gravar o save: {error}"));
    }
}

fn preview(
    rom: &Path,
    skip: u32,
    commands: &Receiver<Command>,
    shared: &Shared,
    ctx: &Context,
) -> Result<()> {
    let cart = Cartridge::load(&rom_file::read(rom)?)?;
    let mut pacer = Pacer::new(refresh_rate(cart.header.region));
    let mut console = Console::new(cart);
    let mut frame = 0;
    while !matches!(commands.try_recv(), Err(TryRecvError::Disconnected)) {
        console.run_frame();
        console.system.apu.take_samples();
        frame += 1;
        if frame < skip {
            continue;
        }
        if frame == skip {
            pacer.restart();
        }
        *lock(&shared.frame) = Some(picture(&console));
        ctx.request_repaint();
        pacer.wait();
    }
    Ok(())
}
