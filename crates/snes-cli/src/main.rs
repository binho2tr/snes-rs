//! Ferramenta de linha de comando para inspecionar, executar e tracear ROMs.

use std::collections::HashSet;
use std::error::Error;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use snes_core::apu::SAMPLE_RATE;
use snes_core::cartridge::{Header, Mapping};
use snes_core::cpu::State;
use snes_core::io::button;
use snes_core::ppu::{WIDTH, to_rgb};
use snes_core::{Cartridge, Console};

const USAGE: &str = "\
uso:
  snes-cli info  <rom>
  snes-cli run   <rom> [--quadros N] [--imagem tela.png] [--audio som.wav] [--texto]
                       [--botoes] [--toques roteiro] [--serie N]
  snes-cli trace <rom> [--instrucoes N] [--pular N] [--saida arquivo] [--botoes]
  snes-cli check <rom ou pasta> [--quadros N] [--imagens pasta]

  info    mostra o cabeçalho
  run     executa, resume o estado e salva a tela; --texto lista o mapa do BG1 como ASCII
  trace   grava cada instrução com registradores e posição do feixe
  --botoes  toca Start e A, como o check
  --toques  aperta botões em quadros certos; @2 é o segundo controle. Exemplo:
            300-310:start,400-900:b+direita,0-200:b@2
  --estados no check, confere se restaurar um estado continua igual
  --serie   grava também uma imagem a cada N quadros, com o número no nome
  check   executa várias ROMs, tocando Start e A, e mostra até onde cada uma foi";

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// Botões seguros entre dois quadros, inclusive.
struct Press {
    from: u64,
    to: u64,
    buttons: u16,
    pad: usize,
}

struct Options {
    path: PathBuf,
    frames: u64,
    instructions: u64,
    skip: u64,
    output: Option<PathBuf>,
    text: bool,
    buttons: bool,
    /// Conferir também se guardar e restaurar o estado não muda nada.
    states: bool,
    script: Vec<Press>,
    series: Option<u64>,
    image: Option<PathBuf>,
    audio: Option<PathBuf>,
    images: Option<PathBuf>,
}

fn parse_options(mut args: impl Iterator<Item = String>) -> Result<Options> {
    let path = args.next().ok_or("faltou o caminho da ROM")?.into();
    let mut options = Options {
        path,
        frames: 600,
        instructions: 10_000,
        skip: 0,
        output: None,
        text: false,
        buttons: false,
        states: false,
        script: Vec::new(),
        series: None,
        image: None,
        audio: None,
        images: None,
    };
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("faltou o valor de {arg}"));
        match arg.as_str() {
            "--quadros" => options.frames = value()?.parse()?,
            "--instrucoes" => options.instructions = value()?.parse()?,
            "--pular" => options.skip = value()?.parse()?,
            "--saida" => options.output = Some(value()?.into()),
            "--imagem" => options.image = Some(value()?.into()),
            "--audio" => options.audio = Some(value()?.into()),
            "--imagens" => options.images = Some(value()?.into()),
            "--botoes" => options.buttons = true,
            "--estados" => options.states = true,
            "--toques" => options.script = parse_script(&value()?)?,
            "--serie" => options.series = Some(value()?.parse::<u64>()?.max(1)),
            "--texto" => options.text = true,
            _ => return Err(format!("opção desconhecida: {arg}").into()),
        }
    }
    Ok(options)
}

fn parse_script(text: &str) -> Result<Vec<Press>> {
    let press = |item: &str| -> Option<Press> {
        let (frames, rest) = item.trim().split_once(':')?;
        let (from, to) = frames.split_once('-').unwrap_or((frames, frames));
        let (names, pad) = rest.split_once('@').unwrap_or((rest, "1"));
        Some(Press {
            from: from.parse().ok()?,
            to: to.parse().ok()?,
            buttons: names.split('+').map(button_by_name).sum::<Option<u16>>()?,
            pad: pad.parse::<usize>().ok().filter(|pad| (1..=2).contains(pad))? - 1,
        })
    };
    text.split(',')
        .map(|item| press(item).ok_or_else(|| format!("toque inválido: {item}").into()))
        .collect()
}

fn button_by_name(name: &str) -> Option<u16> {
    Some(match name {
        "a" => button::A,
        "b" => button::B,
        "x" => button::X,
        "y" => button::Y,
        "l" => button::L,
        "r" => button::R,
        "start" => button::START,
        "select" => button::SELECT,
        "cima" => button::UP,
        "baixo" => button::DOWN,
        "esquerda" => button::LEFT,
        "direita" => button::RIGHT,
        _ => return None,
    })
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let action = match command.as_str() {
        "info" => info,
        "run" => run,
        "trace" => trace,
        "check" => check,
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match parse_options(args).and_then(|options| action(&options)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("erro: {error}");
            ExitCode::FAILURE
        }
    }
}

fn load(path: &Path) -> Result<Cartridge> {
    let data = rom_file::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Cartridge::load(&data)?)
}

fn mapping_name(header: &Header) -> &'static str {
    match header.mapping {
        Mapping::LoRom => "LoROM",
        Mapping::HiRom => "HiROM",
        Mapping::ExLoRom => "ExLoROM",
        Mapping::ExHiRom => "ExHiROM",
    }
}

fn info(options: &Options) -> Result<()> {
    let cart = load(&options.path)?;
    let h = &cart.header;
    println!("Título:   {}", h.title);
    println!("Mapa:     {}{}", mapping_name(h), if h.fast_rom { ", FastROM" } else { "" });
    println!("Região:   {:?}", h.region);
    println!("SRAM:     {} KB", h.sram_size / 1024);
    println!("Checksum: {}", if h.checksum_ok { "confere" } else { "não confere" });
    match h.coprocessor {
        Some(chip) if h.is_supported() => println!("Chip:     {chip}"),
        Some(chip) => println!("Chip:     {chip} (ainda não emulado)"),
        None => println!("Chip:     nenhum"),
    }
    Ok(())
}

fn run(options: &Options) -> Result<()> {
    let mut console = Console::new(load(&options.path)?);
    let start = std::time::Instant::now();
    let mut audio = Vec::new();
    for frame in 0..options.frames {
        let mut pads = [if options.buttons { menu_buttons(frame) } else { 0 }, 0];
        for press in options.script.iter().filter(|p| (p.from..=p.to).contains(&frame)) {
            pads[press.pad] |= press.buttons;
        }
        for (pad, buttons) in pads.into_iter().enumerate() {
            console.system.set_pad(pad, buttons);
        }
        console.run_frame();
        audio.extend(console.system.apu.take_samples());
        if let (Some(interval), Some(path)) = (options.series, &options.image)
            && (frame + 1) % interval == 0
        {
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            save_image(&console, &path.with_file_name(format!("{name}-{:05}.png", frame + 1)))?;
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    let ppu = &console.system.ppu;
    println!(
        "{} quadros em {elapsed:.2} s ({:.0} fps)",
        options.frames,
        options.frames as f64 / elapsed
    );
    println!("CPU:  {}", console.trace_line());
    println!("Tela: {}, modo {}", screen_state(&console), ppu.regs[0x05] & 7);
    println!("NMI:  {}", if console.system.nmi_enabled() { "ligada" } else { "desligada" });
    println!("Som:  {}", sound_state(&console));
    println!("VRAM: {} de 65536 bytes em uso", ppu.vram.iter().filter(|&&b| b != 0).count());
    if options.text {
        print_tilemap(&console);
    }
    if let Some(path) = &options.audio {
        save_wav(&audio, path)?;
    }
    if let Some(path) = &options.image {
        save_image(&console, path)?;
    }
    Ok(())
}

/// Grava o último quadro em PNG, com 512 pixels de largura.
fn save_image(console: &Console, path: &Path) -> Result<()> {
    let ppu = &console.system.ppu;
    let file = BufWriter::new(File::create(path)?);
    let mut encoder = png::Encoder::new(file, WIDTH as u32, ppu.height() as u32);
    encoder.set_color(png::ColorType::Rgb);
    let rgb: Vec<u8> = ppu.frame().iter().flat_map(|&color| to_rgb(color)).collect();
    encoder.write_header()?.write_image_data(&rgb)?;
    Ok(())
}

/// Grava em WAV estéreo de 16 bits.
fn save_wav(samples: &[[i16; 2]], path: &Path) -> Result<()> {
    let size = samples.len() as u32 * 4;
    let mut out = BufWriter::new(File::create(path)?);
    out.write_all(b"RIFF")?;
    out.write_all(&(size + 36).to_le_bytes())?;
    out.write_all(b"WAVEfmt ")?;
    out.write_all(&16u32.to_le_bytes())?;
    for field in [1u16, 2] {
        out.write_all(&field.to_le_bytes())?; // PCM, 2 canais
    }
    out.write_all(&SAMPLE_RATE.to_le_bytes())?;
    out.write_all(&(SAMPLE_RATE * 4).to_le_bytes())?;
    for field in [4u16, 16] {
        out.write_all(&field.to_le_bytes())?; // Bytes por quadro, bits por amostra
    }
    out.write_all(b"data")?;
    out.write_all(&size.to_le_bytes())?;
    for sample in samples.iter().flatten() {
        out.write_all(&sample.to_le_bytes())?;
    }
    out.flush()?;
    Ok(())
}

fn screen_state(console: &Console) -> String {
    let ppu = &console.system.ppu;
    if ppu.forced_blank() { "apagada".into() } else { format!("brilho {}", ppu.brightness()) }
}

fn sound_state(console: &Console) -> String {
    match console.system.apu.smp.pc {
        0xffc0.. => "à espera do driver".into(),
        pc => format!("driver em ${pc:04X}"),
    }
}

/// Muitas ROMs de teste usam o código ASCII como número do tile.
fn print_tilemap(console: &Console) {
    let ppu = &console.system.ppu;
    let base = usize::from(ppu.regs[0x07] >> 2) << 11;
    for row in 0..28 {
        let line: String = (0..32)
            .map(|column| ppu.vram[(base + (row * 32 + column) * 2) & 0xffff])
            .map(|c| if (0x20..0x7f).contains(&c) { c as char } else { '.' })
            .collect();
        println!("  {}", line.trim_end());
    }
}

fn trace(options: &Options) -> Result<()> {
    let mut console = Console::new(load(&options.path)?);
    let mut out: Box<dyn Write> = match &options.output {
        Some(path) => Box::new(BufWriter::new(File::create(path)?)),
        None => Box::new(BufWriter::new(io::stdout().lock())),
    };
    for step in 0..options.skip + options.instructions {
        if step >= options.skip {
            writeln!(out, "{}", console.trace_line())?;
        }
        if options.buttons {
            console.system.set_pad(0, menu_buttons(console.system.frame));
        }
        console.step();
        console.system.apu.take_samples();
    }
    out.flush()?;
    Ok(())
}

fn check(options: &Options) -> Result<()> {
    let roms = rom_file::find(&options.path)?;
    if let Some(folder) = &options.images {
        fs::create_dir_all(folder)?;
    }
    if roms.is_empty() {
        return Err("nenhuma ROM encontrada".into());
    }
    panic::set_hook(Box::new(|_| {}));
    println!("{:<34} {:<8} {:<9} {:<12} Situação", "Arquivo", "Mapa", "Chip", "Tela");
    for path in &roms {
        let name: String =
            path.file_name().unwrap_or_default().to_string_lossy().chars().take(33).collect();
        let row = panic::catch_unwind(AssertUnwindSafe(|| check_rom(path, options)))
            .unwrap_or_else(|_| Ok("ERRO INTERNO DO EMULADOR".into()))
            .unwrap_or_else(|error| format!("não carregou: {error}"));
        println!("{name:<34} {row}");
    }
    println!("\n{} ROMs, {} quadros cada", roms.len(), options.frames);
    Ok(())
}

/// Toques alternados em Start e A, para passar por intros e menus.
fn menu_buttons(frame: u64) -> u16 {
    match frame % 120 {
        60..70 => button::START,
        0..10 if frame >= 120 => button::A,
        _ => 0,
    }
}

/// Restaura o estado em um console novo e segue com os dois por 2 segundos.
fn state_works(console: &Console, frame: u64) -> Result<bool> {
    let mut original = console.clone();
    let mut restored = Console::new(console.system.cart.clone());
    restored.load_state(&console.save_state())?;
    for frame in frame..frame + 120 {
        for console in [&mut original, &mut restored] {
            console.system.set_pad(0, menu_buttons(frame));
            console.run_frame();
        }
        let samples = original.system.apu.take_samples() == restored.system.apu.take_samples();
        if !samples || original.system.ppu.frame() != restored.system.ppu.frame() {
            return Ok(false);
        }
    }
    Ok(original.save_state() == restored.save_state())
}

fn check_rom(path: &Path, options: &Options) -> Result<String> {
    let mut console = Console::new(load(path)?);
    for frame in 1..options.frames {
        console.system.set_pad(0, menu_buttons(frame));
        console.run_frame();
        console.system.apu.take_samples();
    }
    let broken = options.states && !state_works(&console, options.frames)?;
    // No último quadro, poucas instruções diferentes indicam um laço de espera.
    let frame = console.system.frame;
    let port_reads = console.system.apu.port_reads;
    let mut visited = HashSet::new();
    while console.system.frame == frame {
        visited.insert((console.cpu.pbr, console.cpu.pc));
        console.step();
    }
    if let Some(folder) = &options.images {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        save_image(&console, &folder.join(format!("{name}.png")))?;
    }
    let reads = console.system.apu.port_reads - port_reads;
    let at = format!("${:02X}:{:04X}", console.cpu.pbr, console.cpu.pc);
    let status = if console.cpu.state == State::Stopped {
        format!("parou num STP em {at}")
    } else if visited.len() < 12 && reads > 100 {
        format!("espera o som em {at}")
    } else if visited.len() < 12 {
        format!("em laço curto em {at}")
    } else {
        format!("executando ({} instruções distintas no quadro)", visited.len())
    };
    let status = if broken { "O ESTADO RESTAURADO DIVERGIU".into() } else { status };
    let header = &console.system.cart.header;
    Ok(format!(
        "{:<8} {:<9} {:<12} {status}",
        mapping_name(header),
        header.coprocessor.unwrap_or("-"),
        screen_state(&console),
    ))
}
