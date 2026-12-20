# HOS source and distribution review — v0.18.0

Snapshot `229a519ba58510204c820cdc1e13c47aae86136e`, after phases 1–10. This is a technical review, not proof of ownership or legal clearance. [Upstream history, people and notices](THIRD_PARTY.md) remain relevant even for replacement implementations.

## What changed since the first audit

The first review at `5acd7fa` excluded pending UART work. This review includes it (`4fec5a7`). Of 95 tracked paths at the reviewed revision, all 84 paths under `src/`, `tests/`, `tools/` plus `Makefile` and `build.rs` carry `MIT OR Apache-2.0`. Forty of those files credit Andre Richter. All surviving kernel paths carrying his credit in `93bdb54` still do. The old null console notice moved into `src/console.rs`; the translation forwarding module credit is carried in `src/memory/mmu/layout.rs`. Historical Ruby tools are credited in the README. The other 11 paths are two license files, Cargo metadata and lockfile, five Markdown documents and two configuration files.

Rechecked the tutorial [reference tree](https://github.com/rust-embedded/rust-raspberrypi-OS-tutorials/tree/644474cc09f755249f9c55d99a5d1e07a2562fc7). For each code path, compare against tutorial 11 and `common/` sources, excluding Markdown, manifests, JSON and lockfiles. Trim each line; omit lines shorter than 12 characters, copyright and SPDX lines, and lines made solely of `-= /#*`. Sum ordered matching blocks using Python `difflib.SequenceMatcher` with `autojunk=False`, HOS first. Selected results (matches / qualifying HOS lines):

| HOS path | Reference under tutorial 11 | Lines |
| --- | --- | ---: |
| `src/bsp.rs` | same path | 6 / 6 |
| `src/cpu/boot.rs` | same path | 4 / 4 |
| `src/panic_wait.rs` | same path | 17 / 28 |
| `src/main.rs` | same path | 13 / 61 |
| `src/_arch/aarch64/exception/status.rs` | `src/_arch/aarch64/exception.rs` | 10 / 98 |
| `src/_arch/aarch64/cpu/boot.s` | same path | 0 / 46 |
| `src/_arch/aarch64/memory/mmu/translation_table.rs` | same path | 0 / 39 |
| `src/bsp/device_driver/bcm/bcm2xxx_pl011_uart.rs` | same path | 4 / 114 |

Keep the attribution. Some matches are required interfaces or conventional syntax. Zero matches do not prove independence; we inspected earlier work. Bryan requested the direction and attribution. ChatGPT and its coding agents designed and implemented the changes, reviewed interfaces, and ran tests. Neither Git attribution nor the amount of new code establishes copyright eligibility. RusPiRo's precise influence and any unrecorded sources remain unresolved.

## Normal release images

Host: AArch64 macOS, rustc `1.100.0-nightly (c656540d6 2026-08-21)`, LLVM 23.1.0, QEMU 10.0.0. Use `make all BSP=rpi3` and `make all BSP=rpi4` separately; each replaces `kernel8.img`. Record the image before switching boards. Hashes identify this build, not a reproducibility guarantee across toolchains or paths.

| BSP | Bytes | SHA-256 |
| --- | ---: | --- |
| rpi3 | 133272 | `45b420f49164b4b6a757b509783e17ffbf82da2d06df806546dc3fe5dc3e2f4a` |
| rpi4 | 133272 | `f5cba52d52f345dbf1c2f26e8d38982ae8368c04a83c107199239df0add0a88f` |

- `cargo metadata --offline --locked` with each board and target filter found only `hos`. No gems, vendored Ruby or Docker image are needed. Host Python uses its standard library. This does **not** mean that all bytes in the image originated in HOS.
- On each ELF, `rust-nm --undefined-only` and `rust-readobj --needed-libs` showed no unresolved symbols or dynamic libraries. `rust-nm --demangle` showed Rust `core` symbols. The installed `library/core/Cargo.toml` specifies MIT OR Apache-2.0.
- Rebuilt with `cargo rustc` using the matching Makefile flags, separate output directories and `-- -C link-arg=-Map=…` with absolute map paths. `rust-objcopy --strip-all -O binary` yielded matching hashes. Both maps resolve `memcmp`, `memset` and `memcpy` to Rust's `compiler_builtins` archive. Its manifest declares `MIT AND Apache-2.0 WITH LLVM-exception AND (MIT OR Apache-2.0)`. The [bundled license text](LICENSES/Rust-compiler-builtins.txt) is copied unchanged from the matching rust-src `library/compiler-builtins/LICENSE.txt`.

## v0.24.0 supplement — graphical simulation

The historical v0.18.0 fingerprints above do not describe these builds. Bryan Maynard supplied [Kenney's Micro Roguelike 1.4](THIRD_PARTY.md#micro-roguelike-artwork) (CC0) and requested its use. `tools/kenney.py` repacks the original indexed image with Python's standard library. `make graphics_image` verifies the result and copies the original notice to `target/graphics/<BSP>/Kenney-CC0.txt`. Include that credit alongside graphical builds in addition to the software notices below. This supplement records the art change, not a new audit of the entire release.

| File | SHA-256 |
| --- | --- |
| `assets/kenney_micro-roguelike/Tilemap/colored_tilemap_packed.png` | `a3ef37b07dfee7367f17513d0d3ff1256e2cc208af76bd094666b61db69d3812` |
| `src/kenney.bin` | `cd1bfeabcca2dd8a1223ce0a859b1c3c3bd0f122670e4c9f72c5bf02c7ce5640` |

## v0.25.0 supplement — adventure

The opt-in `adventure` image uses the same Kenney Micro Roguelike 1.4 CC0 atlas and conversion as above. `make adventure_image` verifies it and places the original credit at `target/adventure/<BSP>/Kenney-CC0.txt`. Include it with the software notices. See [artwork credits](THIRD_PARTY.md#micro-roguelike-artwork) for the additional sprite IDs. The per-board `saves/` images are local player data, not release artifacts.

## v0.26.0 supplement — playable filesystem

`make explorer_image` verifies the same [Kenney Micro Roguelike 1.4 CC0 atlas](THIRD_PARTY.md#micro-roguelike-artwork) and copies its original notice to `target/explorer/<BSP>/Kenney-CC0.txt`. Include it with the software notices. The [demo generator](tools/library_disk.py) builds HOSFS media from examples and a story written for this phase with ChatGPT assistance. It does not sample user files or adventure saves. Images supplied through `LIBRARY` are not release artifacts.

## Before distributing

Ship the relevant source and runtime notices alongside the raw image, not just in a Git checkout: [MIT](LICENSE-MIT), [Apache-2.0](LICENSE-APACHE), [third-party credits](THIRD_PARTY.md), and [compiler-builtins terms](LICENSES/Rust-compiler-builtins.txt). Preserve the notices in source distributions. Refresh the inventory for any new version, toolchain, bundled firmware, board files, SDK or host tools. No firmware, physical device, third-party chainloader, or commercial bundle was audited. LTO can obscure origins. Do not treat these checks as an exhaustive license scan or as authority to relicense the tree.
