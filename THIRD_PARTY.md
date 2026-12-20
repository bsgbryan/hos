# People and projects behind HOS

Building HOS from scratch is a goal, not a claim that the existing implementation started on a blank page. Bryan Maynard wants the people whose work made this system possible to be credited where that work is used, even after an implementation is replaced.

## Tutorial lineage

Thank you to **Andre Richter** and the [Rust Raspberry Pi OS Tutorials contributors](https://github.com/rust-embedded/rust-raspberrypi-OS-tutorials/graphs/contributors). The history of tutorial 11 and common tooling through `644474cc` also records James Zow, Bryan Lee, Hamish Poole, Pavel Shirshov and lightning1141. This credits contributions to the upstream project, not authorship of every HOS file.

HOS followed the tutorials from `48f9d73` through `e9f79a4`. The path map below describes the pre-remediation snapshot `4fec5a7`. The reference trees are [ac3ea0e6](https://github.com/rust-embedded/rust-raspberrypi-OS-tutorials/tree/ac3ea0e616ccf1da6ac83206490e50034ee35072) and [644474cc](https://github.com/rust-embedded/rust-raspberrypi-OS-tutorials/tree/644474cc09f755249f9c55d99a5d1e07a2562fc7). Neither is asserted to be the exact checkout used. Preserve the individual notices, including those for modified sources.

| HOS paths at the baseline | Upstream and evidence |
| --- | --- |
| `src/` files present at `e9f79a4`, `Makefile`, `build.rs`, `tests/boot_test_string.rb` | Compare the same paths under `11_exceptions_part1_groundwork/`. Boot, exception, MMU, board drivers, console, printing and build infrastructure share tutorial history. `src/bsp.rs` and `src/cpu/boot.rs` match after removing notices and trimming lines. Later replacements at the same path are not automatically copies. |
| `tools/tests/*.rb` | All five files match `common/tests/` after dropping copyright lines and normalizing whitespace. |
| `tools/serial/`, `tools/*.mk`, `Gemfile`, both license files | Byte matches to `ac3ea0e6` under `common/` or at the root. |

Tutorial terms: [MIT](LICENSE-MIT) **or** [Apache 2.0](LICENSE-APACHE). The older MIT text names the respective authors, 2018–2022; the later reference reads “Copyright (C) 2018-2023 by the respective authors”. The MIT permission and warranty terms in LICENSE-MIT apply with that notice as well. No standalone NOTICE was found in either reference tree.

Thanks also to [RusPiRo](https://github.com/RusPiRo), credited since `4524fc4`. No specific copied files or revision have been established. Keep that question open rather than assigning a license by inference.

## Dependencies at `4fec5a7`

- [aarch64-cpu 10.0.0](https://crates.io/crates/aarch64-cpu/10.0.0): Copyright (C) 2018-2023 by the respective authors. [tock-registers 0.9.0](https://crates.io/crates/tock-registers/0.9.0): Copyright Tock Contributors 2022. Each offered MIT or Apache-2.0. For MIT distribution include these notices and the permission and warranty text in LICENSE-MIT. For Apache distribution follow section 4 of LICENSE-APACHE.
- Host tooling, not kernel dependencies: `colorize` and `serialport` ship GPL v2 texts; check exact version terms before bundling. `bindata`, `rexml` (BSD-2-Clause), `json` (Ruby), `racc` (Ruby/BSD-2-Clause), and `ast`, `elftools`, `parallel`, `parser`, `rainbow`, `regexp_parser`, `rubocop`, `rubocop-ast`, `ruby-progressbar`, `unicode-display_width` (MIT) were recorded in the historical `Gemfile.lock`. Do not treat this summary as a license bundle for distributing the gems.

## Current kernel distribution

See the [second audit](PROVENANCE.md) for the build fingerprints and distribution checklist. Thank you to the Rust Project developers and compiler-builtins contributors. The kernel contains Rust `core` (MIT OR Apache-2.0) and compiler-provided memory routines ([compiler-builtins license and LLVM exception](LICENSES/Rust-compiler-builtins.txt)). The two historical Cargo dependencies and the Ruby tooling above are no longer required.

## Micro Roguelike artwork

**[Kenney](https://www.kenney.nl/)** created and distributed [Micro Roguelike](https://kenney.nl/assets/micro-roguelike) 1.4 under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/). Bryan Maynard supplied the pack. HOS retains the original [notice](assets/kenney_micro-roguelike/License.txt), [sheet notes](assets/kenney_micro-roguelike/Tilesheet.txt) and [packed color PNG](assets/kenney_micro-roguelike/Tilemap/colored_tilemap_packed.png). Unlike the spaced sheet, the packed sheet has no gutters.

[The converter](tools/kenney.py) rearranges the 16×10 grid into 160 consecutive 8×8 tiles and pads the RGBA palette in `src/kenney.bin`. The `graphics`, `adventure` and `explorer` images embed this art; ordinary and headless simulation images do not. HOS selects walls (1, 66), ground details (68, 69) and the player (5) for its own simulation layout. The [adventure map](apps/adventure/src/adventure.rs) also uses the guide and scouts (8), ground (17), gate (36–37), key (90), chest (92–93), hazards (99) and potion (135). HOS draws its own bitmap text, facing markers and HUD in [the scene renderer](apps/adventure/src/scene.rs). Kenney's sample scene is not used. Credit is appreciated, not required by CC0.

The [library renderer](apps/explorer/src/library.rs) uses Kenney's player (5) to mark the selected entry. HOS draws the room, doors, chests and printable ASCII bitmap font directly; no additional art or font was imported.

## Maintaining attribution

Record sources, versions, copied paths and modifications in the same change as an import. Keep upstream notices and add a modification notice where appropriate. Recheck licenses of actual distributed artifacts, including compiler runtime components, firmware, host tools and images. An external build requirement is not automatically part of a kernel distribution. Retain this historical record when removing code; attribution is not a claim of endorsement.

## Legion ECS

[Legion](https://github.com/bsgbryan/legion/tree/58e3a396032e735eb9a30bcf1e20c832aaa27181) v0.1.0 adapts the HOS ECS from `d7acf10` at `f531ccc` into a portable Rust core. Bryan Maynard directed the extraction; ChatGPT adapted the implementation and tests. Retain [MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE) and the modification notices in Legion. Both license texts match those in Legion. This is not the unrelated crates.io ECS of the same name. HOS retains the scheduling and worker adapter. No Frea TypeScript code is embedded.
