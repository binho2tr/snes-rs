# snes-rs

[Read in English](README.md)

Emulador de Super Nintendo em Rust, com foco em precisão no desktop.
Escrito do zero; o Snes9x serve para comparar resultados. A exceção é o DSP-4 (veja o fim).

## Estado

| Parte | Situação |
|---|---|
| CPU 65C816, com interrupções | pronta |
| Barramento, LoROM/HiROM/ExHiROM, SRAM | pronto |
| DMA, HDMA, timers, controles, multiplicação e divisão | prontos |
| PPU: modos 0 a 7, sprites, janelas, mistura, mosaico, interlace | pronta |
| Janela, teclado, controle e save em desktop | prontos |
| SPC700 e DSP de som | prontos |
| SuperFX, SA-1 e CX4 | prontos |
| DSP-1 e DSP-4 | prontos, reproduzindo os comandos |
| DSP-2, DSP-3, S-DD1, SPC7110 | a fazer |

Roda jogos com imagem e som, menos os que dependem de um chip ainda não emulado.

## Estrutura

- `crates/snes-core`: o emulador. `no_std`, sem dependências e sem `unsafe`.
- `crates/snes-desktop`: a janela, que gera o executável `snes-rs`.
- `crates/snes-cli`: ferramenta de linha de comando.
- `crates/rom-file`: leitura de ROMs, soltas ou em `.zip`.
- `crates/sst-65816` e `crates/sst-spc700`: testes por instrução das duas CPUs.

A CPU faz uma chamada ao trait `Bus` por ciclo (`read`, `write` ou `idle`). O
barramento cobra os master clocks e avança o resto do console, então a
sincronização por ciclo não depende de nada dentro da CPU.

## Baixar

Os pacotes para Windows e Linux ficam em
[Releases](https://github.com/binho2tr/snes-rs/releases). Para lançar outra versão,
mude `version` no `Cargo.toml`, atualize `NOTAS.md` e envie uma etiqueta `vX.Y.Z`: o
GitHub compila, testa e publica.

## Jogar

```
cargo run --release -p snes-desktop
```

Na primeira vez, escolha a pasta das ROMs. O executável fica em
`target/release/snes-rs` e também aceita uma ROM ou uma pasta como argumento.

A tela inicial mostra o jogo selecionado rodando ao vivo e as fileiras de
recentes, favoritos e gêneros. Os gêneros saem dos nomes dos arquivos
(`library.rs`) e, quando o nome não diz, do banco do libretro.

As caixas, as fichas e as histórias em português e em inglês são baixadas uma vez,
em segundo plano, e ficam no computador (`catalog.rs`). A Wikipédia recebe um
pedido por segundo, então as histórias de uma coleção grande levam alguns minutos.
Dá para desligar em Configurações, Biblioteca. Sem caixa, a capa é uma tela do
próprio jogo. Para usar outra, abra o menu do jogo e escolha "Usar esta tela como
capa", ou ponha uma imagem com o nome da ROM na pasta `capas`.

Ao sair de um jogo, o momento é guardado, e "Continuar" volta a ele. Há ainda um
estado rápido e seis lugares por jogo, em `estados`. Um estado só abre na mesma ROM.
Antes de restaurar, o save atual é copiado para um arquivo `.srm.antes`.

Os filtros de vídeo rodam na placa de vídeo (`ui/picture.rs` e `shaders/`): pixels
uniformes, bilinear, Scale2x, xBR, linhas de varredura, TV de tubo, Trinitron,
monitor profissional, vídeo composto NTSC, antena e LCD. No menu do jogo, "Filtros de
vídeo" mostra o resultado na hora e deixa ajustar cada parte. Se a placa não
aceitar os filtros, a imagem aparece sem eles.

| Nos menus | Teclado | Controle |
|---|---|---|
| Navegar | setas | direcional |
| Escolher | Enter | B (o de baixo) ou Start |
| Voltar | Esc | A (o da direita) |
| Minha lista | F | X ou Y |
| Seção anterior e próxima, nas configurações | PageUp, PageDown | L, R |
| Menu, com a opção de fechar | Esc, na tela inicial | L3 e R3 juntos |

| No jogo | Função |
|---|---|
| Setas, Z X A S, Q W | direcional, B A Y X, L R (dá para trocar) |
| Enter, Backspace | Start, Select |
| Esc; L3 e R3 juntos; ou Start e Select seguros | menu |
| F5, F8 | guarda e restaura o estado rápido |
| F9, F11 | reset, tela cheia |
| P, Tab | pausa, acelera |

Configurações, perfil, saves, estados e capas ficam em `%APPDATA%\snes-rs` (no Linux,
`~/.local/share/snes-rs`). Saves da pasta `saves/`, usada até a versão 0.6, são
copiados na primeira vez que o jogo abre. O original não é alterado.

## Ferramentas

```
cargo run --release -p snes-cli -- info  jogo.sfc
cargo run --release -p snes-cli -- run   jogo.sfc --quadros 600 --imagem tela.png --audio som.wav
cargo run --release -p snes-cli -- run   jogo.sfc --toques 300-310:start,400-900:b+direita --imagem t.png --serie 100
cargo run --release -p snes-cli -- trace jogo.sfc --instrucoes 50000 --saida trace.txt
cargo run --release -p snes-cli -- check pasta/das/roms --imagens telas
```

`check` executa todas as ROMs da pasta, sem alterá-las, mostra até onde cada
uma chegou e, com `--imagens`, salva a tela de cada uma.

## Limitações conhecidas

- O refresh da WRAM e a entrada do HDMA usam posições fixas na linha; no console
  elas variam alguns clocks.
- O DSP de som calcula cada amostra de uma vez, em vez de espalhar as etapas
  pelos 32 ciclos.
- O SA-1 e o SuperFX não perdem tempo disputando a memória com a CPU principal.
- O DSP-4 responde na hora. O programa interno do chip não vem na ROM do jogo.
- Mudanças de registrador no meio da linha têm precisão de um pixel, sem os
  atrasos internos de busca da PPU.

## Testes

```
cargo test
```

Testes por instrução (o download ocupa 2,6 GB em disco):

```
git clone --depth 1 https://github.com/SingleStepTests/65816 ../65816
cargo run --release -p sst-65816 -- ../65816/v1
cargo run --release -p sst-65816 -- ../65816/v1 a9     # só um opcode
```

O mesmo para o SPC700:

```
git clone --depth 1 https://github.com/SingleStepTests/spc700 ../spc700
cargo run --release -p sst-spc700 -- ../spc700/v1
```

Benchmark da CPU:

```
cargo run --release -p snes-core --example bench
```

## Licença

O código escrito para o snes-rs usa a [licença MIT](LICENSE). A exceção é o `dsp4.rs`, só
para uso não comercial. Como ele entra na compilação, o limite vale também para os
programas prontos. Os detalhes estão em [licencas](licencas/README.md).

A maior parte do código foi escrita com um assistente de IA (Claude), dirigido e testado
pelo autor.

## Origem do que foi reaproveitado

- `dsp4.rs` segue o protocolo e as fórmulas do `dsp4.cpp` do Snes9x, cuja licença
  só permite uso não comercial.
- Os textos das licenças do Snes9x e do ares estão em `licencas/`.
- `dsp1.rs` é próprio. O funcionamento do chip foi levantado por Overload, The Dumper,
  Neviksti e Andreas Naive, e as respostas foram comparadas com as do bsnes.
- As instruções do CX4 seguem as documentadas pelo projeto ares (licença ISC).
- O filtro xBR segue as regras do xBR de Hyllian (licença MIT), reescritas aqui. Os
  outros filtros são próprios.
- A fonte Figtree, em `crates/snes-desktop/assets`, tem licença OFL.
- As fichas vêm do libretro-database e as caixas, do libretro-thumbnails.
- As histórias são da Wikipédia (CC BY-SA 4.0), com o artigo citado na tela. Os
  resumos de `assets/resumos.tsv` foram escritos para o projeto, para jogos sem
  artigo em português.
