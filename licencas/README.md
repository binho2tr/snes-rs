# Third-party licenses / Licenças de terceiros

The MIT license in the root `LICENSE` file covers the code written for snes-rs. It does
**not** cover the parts below, which keep their own terms.

| Part | Terms | Text |
|---|---|---|
| `crates/snes-core/src/dsp4.rs` | Snes9x license, **non-commercial use only** | `snes9x.txt` |
| CX4 instruction behavior in `crates/snes-core/src/cx4.rs` | ISC (ares) | `ares.txt` |
| Figtree font, in `crates/snes-desktop/assets` | SIL OFL 1.1 | `crates/snes-desktop/assets/OFL.txt` |

Because `dsp4.rs` is compiled in, **the ready-made binaries and any build that includes it
are for non-commercial use only**. Removing that file lifts this restriction.

---

A licença MIT do arquivo `LICENSE` vale para o código escrito para o snes-rs, e não para as
partes da tabela. Como o `dsp4.rs` entra na compilação, **os programas prontos e qualquer
versão que o inclua são só para uso não comercial**. Sem esse arquivo, a restrição some.
