Primeira versão completa do snes-rs, um emulador de Super Nintendo escrito em Rust.

**Baixar**
- **Windows:** `snes-rs-1.0.0-windows-x64.zip`. Extraia e abra o `snes-rs.exe`. O
  programa não é assinado, então o Windows pode avisar na primeira vez.
- **Linux:** `snes-rs-1.0.0-linux-x64.tar.gz`.

Nenhum jogo vem junto. Na primeira vez, o programa pede a pasta das suas ROMs.

**O que tem**
- CPU, vídeo e som do console, e os chips Super FX, SA-1, CX4 e DSP-4.
- Biblioteca com caixas, fichas e histórias em português e inglês.
- Continuar de onde parou, estado rápido e seis lugares por jogo.
- Filtros de vídeo: xBR, Scale2x, linhas, TV de tubo, Trinitron, NTSC e LCD.
- Teclado e controles USB. L3 e R3 juntos abrem o menu, no jogo e fora dele.

**Ainda não funciona**
- Jogos com DSP-1 a DSP-3 (como Super Mario Kart e Pilotwings), S-DD1 (Star Ocean) ou
  SPC7110.
- Jelly Boy 1 e 2 param à espera do som.

O DSP-4 segue o código do Snes9x, cuja licença só permite uso não comercial.
