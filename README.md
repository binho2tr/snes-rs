# snes-rs

A Super Nintendo emulator for the desktop, written in Rust.

[Leia em português](README.pt-BR.md) · [Download](https://github.com/binho2tr/snes-rs/releases/latest)

![Home screen, with the selected game on top and rows of box art](docs/home.jpg)

## Features

- **Cycle-stepped core:** 65C816, SPC700, sound DSP, DMA/HDMA and every PPU mode. The core
  is `no_std`, with no dependencies and no `unsafe`.
- **Cartridge chips:** SuperFX, SA-1, CX4, DSP-1 and DSP-4.
- **Game library:** box art, facts and stories are downloaded once and kept on disk. You can
  turn downloads off.
- **Save states:** resume where you left off, plus a quick state and six slots per game.
- **GPU video filters:** scanlines, CRT, Trinitron, NTSC composite, RF, LCD, Scale2x and xBR,
  all adjustable while you play.
- **Keyboard and USB gamepads:** L3 + R3 opens the menu.

The interface is in Brazilian Portuguese only for now. Game stories are available in
Portuguese and English.

| CRT filter | Filter settings |
|---|---|
| ![Super Mario Kart with the CRT filter](docs/crt.jpg) | ![Filter settings beside the running game](docs/filters.jpg) |

![Game page, with summary, box art and facts](docs/details.jpg)

## Download

Windows and Linux builds are on the
[Releases](https://github.com/binho2tr/snes-rs/releases/latest) page. Unpack and open
`snes-rs`. The Windows build is not signed, so Windows may warn you the first time.

No games are included. On first run, the program asks for your ROM folder.

## Build

With a recent stable Rust:

```
cargo run --release -p snes-desktop
```

On Debian or Ubuntu, first install
`libasound2-dev libudev-dev libssl-dev libgtk-3-dev`.

## Controls

| In game | |
|---|---|
| Arrows, Z X A S, Q W | D-pad, B A Y X, L R (can be changed) |
| Enter, Backspace | Start, Select |
| Esc, or L3 + R3 | Menu |
| F5, F8 | Save and load the quick state |
| F9, F11 | Reset, full screen |
| P, Tab | Pause, fast-forward |

## Compatibility

| Status | |
|---|---|
| Not supported yet | Games with DSP-2, DSP-3, S-DD1 (Star Ocean) or SPC7110 |
| Known problem | Jelly Boy 1 and 2 stop while waiting for the sound processor |
| Little tested | DSP-1 games other than Super Mario Kart |

Found a game that misbehaves? Please
[open an issue](https://github.com/binho2tr/snes-rs/issues) with the game name, where it
happens and a screenshot. Please do not attach ROMs.

## How it is tested

- Unit tests run on Windows and Linux on every push.
- Both CPUs can be checked against the per-instruction
  [SingleStepTests](https://github.com/SingleStepTests).
- DSP-1 results matched bsnes on more than 10 million random commands.

Architecture, command-line tools and known accuracy limits are described in the
[Portuguese README](README.pt-BR.md).

## Use of AI

Most of the code was written with an AI assistant (Claude), directed and tested by the
author.

## License

The code written for snes-rs is under the [MIT license](LICENSE).

**Exception:** `dsp4.rs` follows Snes9x and is for **non-commercial use only**. It is part
of the default build, so the same limit applies to the downloads. See
[licencas](licencas/README.md) for this and other third-party terms.

Thanks to Snes9x, ares, bsnes, libretro, SingleStepTests, Hyllian (xBR), and to Overload,
The Dumper, Neviksti and Andreas Naive for their research on the DSP chips. Stories come from
Wikipedia (CC BY-SA 4.0).

Super Nintendo is a trademark of Nintendo. This project is not affiliated with Nintendo.
