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

## v0.27.0 review

**Decision: retain the recorded grants. No new commercial permission or PolyForm designation.** The [inventory](LICENSES/inventory.tsv) maps exact paths to the following review groups. Groups describe introduction and purpose, not independent ownership or permanent package boundaries. `base` covers the tree at `ce57ed2` (including the prior remediation above); `integration` identifies its paths modified through `54141e4`. Compare `git diff --name-status ce57ed2 54141e4`: 44 additions (40 dual-marked sources and four art/notice paths), 27 modifications, no deletions. All 124 code paths at `54141e4` carry the dual identifier; 40 credit Andre Richter. No removal of existing copyright or tutorial modification lines appeared in that diff. See [prior source history and unresolved RusPiRo attribution](THIRD_PARTY.md#tutorial-lineage). This is a path, notice and recorded-history review, not a line-by-line originality audit.

| Group | Evidence and treatment |
| --- | --- |
| `block` | `5972c68`: SDHCI, RAM and dispatch extend the existing kernel's board, channel and scheduler interfaces. Keep with the foundation. |
| `hosfs` | `5354190`, `7245295`: HOSFS and recovery build on block storage and frames. Keep the current service and tests together. Review any standalone filesystem extraction separately. |
| `ecs` | `d7acf10`: world, runner and tests. A reusable world could be a future boundary; separate it from scheduler and channel integration first. |
| `simulation` | `36ab0a1`: headless gameplay, timing and checkpoints. Review future game logic separately from UART and filesystem adapters. |
| `graphics` | `aaa4230`, `ae543a7`: mailbox, raster, presentation, conversion and tests. Board setup belongs with the kernel; future renderer work is a candidate, not the atlas. |
| `kenney` | `aaa4230`: Kenney authored Micro Roguelike 1.4, supplied by Bryan. Original PNG, notes, CC0 evidence and generated atlas retain their separate treatment above. |
| `adventure` | `7922cb8`: quest, scene, checkpoint integration and fixtures. Future game content is a candidate; shared timing, HOSFS and Kenney material are not automatically part of that boundary. |
| `explorer` | `54141e4`: browser, reader, library scene, adapter, generated demo story and tests. Review application and content rights separately from HOSFS and the art. |
| `integration` | Existing kernel entry, MMU, board and runtime glue, tests, tools, build, editor and policy documents. Includes wiki index `a10262b`, host alignment `cd998c7`, ignore rule `6d87106` and editor checks `563c7b1`. Keep prior notices, including changes within files. |

Bryan Maynard directed the phases. Implementation commit messages record ChatGPT assistance with code, tests and documentation; Git identities are not authorship evidence. No new third-party implementation was identified in the recorded additions. No independent rights clearance, assignment or permission to restrict these groups is established. At review, local `origin/main` pointed to `6d87106` (through graphics); `7922cb8`, `563c7b1` and `54141e4` were ahead. No local tags were present. Remote releases, other copies, external agreements and actual distribution are unverified. **Before publishing the pending applications**, Bryan should confirm distribution history, human contributions, licensor, permissions and intended boundaries; consult rightsholders or counsel on uncertainty, including protectability of AI-assisted material. Do not infer that a local commit can be relicensed.

### Review changes in this phase

Bryan requested the controls, version increment and stronger instructions. ChatGPT extended existing HOS host diagnostics (`tests/licensing.py`, `Makefile`) and licensing documentation (`LICENSES/inventory.tsv`, `AGENTS.md`, `CONTRIBUTING.md`, `LICENSING.md`, `PROVENANCE.md`, `README.md`); `Cargo.toml` and `Cargo.lock` advance the same package. `review` denotes the two added paths. The test is specific to this checkout's existing build and notice rules, not a standalone licensing product. The inventory records existing facts, not new permissions. These extensions follow the existing tests/docs policy; no external implementation imported or separate grant claimed. Human review and external wiki/release updates remain pending.

## Workspace review after v0.27.0

Bryan requested a Cargo workspace and a licensing decision before commit. ChatGPT prepared the build and test migration. `tests/Cargo.toml` (inventory group `review`) is metadata for the existing six native test harnesses, not a new independently licensed application. It references the same `build.rs` and existing source paths; no implementation or attribution was moved or imported. `Cargo.toml`, `Cargo.lock`, `Makefile`, `build.rs`, `tests/bsp_diagnostics.py` and `tests/licensing.py` extend existing build and diagnostic infrastructure. `README.md`, `LICENSING.md`, `LICENSES/inventory.tsv` and this record describe the boundary. Both packages retain the existing software terms and the upstream exceptions above. No new grant is inferred from the request.

At local `3d0fe0f`, `git ls-remote --heads --tags https://github.com/bsgbryan/hos.git` reported `main` at `6d87106`, one other branch (`11-fix-keyboard-input-interrupt-handler`, `7b733b6`) and no tags. This does not establish that no copies were shared. Bryan separately reported that he did not distribute the adventure or explorer sources or binaries outside his local development environment.

### Personal project and application decision

Bryan Maynard confirmed HOS is his personal project. He directed the work and reported that he did not author the implementation, written game content or artwork. ChatGPT generated the application code, drawings in code and demo story in `tools/library_disk.py`; Kenney's supplied art remains CC0. Bryan reported no additional contributors or agreements beyond the project record. His approval names Bryan personally as intended licensor **only where he holds the necessary rights**. MayB Games is a potential commercial user, not an owner or licensor of HOS; no assignment or special grant is made. Public license rights are unaffected.

Historical decision (prospective model superseded by [the permissive policy](#permissive-hos-policy)): Bryan approved preserving existing declarations where rights are unresolved and the prospective noncommercial model for eligible, separately cleared material. Neither nondistribution nor AI assistance establishes protectability, ownership or authority to impose restrictions. Retain the existing dual declarations, including for the story generator; no PolyForm designation. Seek appropriate rights review before distributing the applications or offering separate terms. External wiki and release updates remain pending.

ChatGPT migrated the existing `adventure` (`7922cb8`) and `explorer` (`54141e4`) images at Bryan's request. `apps/adventure/Cargo.toml` and `apps/explorer/Cargo.toml` are build metadata for those same components. `src/{adventure,scene}.rs` moved unchanged to `apps/adventure/src/` and `src/{explorer,library,reader}.rs` to `apps/explorer/src/` with the same basenames, headers and credits. `src/main.rs` and `tests/unit.rs` reference those paths; `THIRD_PARTY.md` updates links only. Both images reuse the kernel, runtime and rasterizer, not independently licensed copies. Package boundaries are for building, not proof of legal separability.

## v0.28.0 — writable explorer

Bryan Maynard requested the next explorer phase and version bump. ChatGPT extended existing HOSFS (`src/fs.rs`, `src/fs/native.rs`, `src/fs/service.rs`, `src/fs/tests.rs`) and the existing library browser, page buffer, renderer and console (`apps/explorer/src/explorer.rs`, `apps/explorer/src/reader.rs`, `apps/explorer/src/library.rs`, `src/runtime.rs`, `src/runtime/explorer.rs`). The editing controls use these existing components, not a separate editor application. `Cargo.toml`, `Cargo.lock`, `apps/explorer/Cargo.toml`, `Makefile`, `.gitignore`, `tests/explorer_boot.py`, `tests/bsp_diagnostics.py` and `README.md` integrate the opt-in image and disposable test media. These are extensions of the inventoried dual-marked components above, not new grants. No third-party implementation, assets or license changes. Retain Kenney's notice with the writable image. Generated working disks are local user data, not distribution artifacts. External wiki and release updates are pending.

## v0.29.0 — combined desktop image

Bryan Maynard requested village navigation and switching between existing experiences. ChatGPT extended the existing explorer's navigation and rendering (`apps/explorer/src/explorer.rs`, `apps/explorer/src/library.rs`), the adventure controls and canvas interface (`apps/adventure/src/adventure.rs`, `apps/adventure/src/scene.rs`), and their kernel integration (`src/runtime.rs`, `src/runtime/explorer.rs`, `src/runtime/checkpoint.rs`). The village is the explorer's home view, the observatory a snapshot of kernel counters, not new standalone applications. The same Kenney Micro Roguelike 1.4 CC0 player is used on original programmatically drawn village scenery. Preserve the existing artwork credit with `target/desktop/<BSP>/kernel8.img`.

`Cargo.toml`, `Cargo.lock`, `build.rs`, `Makefile`, `.gitignore`, `tools/library_disk.py`, `tests/Cargo.toml`, `tests/bsp_diagnostics.py`, `tests/library_disk_test.py`, `tests/explorer_boot.py` and `README.md` extend existing dual-marked build, media, validation and documentation paths. No imported implementation or change of grants. Generated `saves/<BSP>/village.img` is local user data, not a release artifact. External wiki and release documentation remain pending.

## Native lint maintenance after 07d729c

Bryan requested strict Clippy fixes. ChatGPT maintained the existing driver and MMU code and host fixtures in `src/driver.rs`, `src/bsp/device_driver/{uart_rx,uart_tx}.rs`, `src/_arch/aarch64/memory/mmu/translation_table.rs`, `src/block/sd.rs`, `tests/register_io.rs`, `tests/irq/mod.rs` and `apps/explorer/src/{explorer,reader}.rs`. Constructor delegation, descriptor reuse and test expression changes extend the inventoried dual-marked components only. Existing source credits and upstream exceptions remain; no imported code or new permissions.

## v0.30.0 — village preferences and bookmarks

Bryan Maynard requested the next desktop phase and version increment. ChatGPT extended the existing village from 07d729c in `apps/explorer/src/explorer.rs` (preferences, session encoding and browser lifecycle), `apps/explorer/src/library.rs` (original pixel scenery and settings using the same Kenney CC0 player), `src/runtime/explorer.rs` (existing console and block service integration) and `src/runtime.rs` (controls). `tests/explorer_boot.py`, `README.md`, `Cargo.toml`, `Cargo.lock` and this record extend the existing native/QEMU validation, documentation and version metadata. The marked village disk's session sectors are local user data, not bundled material. No independent application, new grant or external code; retain existing inventoried dual declarations and art notices. External wiki and release updates remain pending.

## v0.31.0 — graphical desktop controls

Bryan Maynard requested the next interaction phase and feature bump. ChatGPT extended the existing v0.30 desktop in `apps/explorer/src/explorer.rs` (button routing, timed movement, preference and contextual choices), `apps/explorer/src/library.rs` (menu and keyboard drawing using the existing font), `src/runtime/explorer.rs` and `src/runtime.rs` (UART adapter, alarms and help). `tests/explorer_boot.py`, `README.md`, `Cargo.toml`, `Cargo.lock` and this record extend the same validation, documentation and build paths. These controls belong to the existing browser and console, not a new independent service. Retain the inventoried dual declarations and upstream exceptions including Kenney CC0. No external implementation, artwork or new licensing grant. External wiki and release updates remain pending.

## v0.32.0 — desktop lifecycle

Bryan Maynard requested the next desktop phase, feature bump and local commit. ChatGPT extracted and adapted desktop routing from `src/runtime/explorer.rs` at 5645a41 into `apps/explorer/src/desktop.rs` (inventory group `explorer`), with the village registry, resource checks and native tests. This is an internal extension of the same statically linked desktop, not a standalone application or independently licensed service. The source adapter is dual-marked with no additional attribution lines; preserve that grant and all existing upstream exceptions. No third-party implementation or new permission is claimed.

`apps/explorer/src/explorer.rs`, `apps/explorer/src/library.rs`, `apps/adventure/src/adventure.rs`, `src/runtime/explorer.rs` and `src/runtime.rs` integrate the existing browser, game, display and console. ChatGPT extended the dual-marked checkpoint adapter and fixture (`src/runtime/checkpoint.rs`, `tests/checkpoint.rs`) to distinguish release failures from ordinary diagnostics. `tests/explorer_boot.py`, `LICENSES/inventory.tsv`, `README.md`, `Cargo.toml`, `Cargo.lock` and this record extend existing tests, build and documentation. Retain Kenney CC0 notices. External wiki and release updates remain pending.

## Legion extraction decision — Phase 23

Bryan Maynard explicitly approved independent Legion as his personal project, not owned by MayB Games, retaining MIT OR Apache-2.0 on the existing ECS and approving those terms for new Legion software to the extent he holds the rights. He reports no additional contributors or agreements. ChatGPT adapts the HOS ECS from d7acf10 at f531ccc (src/ecs.rs, src/ecs/runner.rs, src/ecs/tests.rs) into the separate Legion workspace. HOS keeps its existing dual-marked scheduling adapter and validation. Existing software, documentation and build extensions retain inventoried grants and exceptions. This is not permission to relicense unrelated applications or art. See the Legion decision record for the independent boundary. Preserve previous notices and audit any distribution separately.

HOS v0.33.0 pins `bsgbryan-legion` v0.1.0 at `58e3a396032e735eb9a30bcf1e20c832aaa27181` in `Cargo.toml` and `Cargo.lock`. `apps/adventure/Cargo.toml`, `apps/explorer/Cargo.toml` and `tests/Cargo.toml` inherit this dependency. `Makefile` and `tests/bsp_diagnostics.py` resolve the same source for direct rustc checks, including non-transferable world and runner tests. `tests/licensing.py` checks the package graph and rejects pin changes. `README.md`, `LICENSING.md`, `THIRD_PARTY.md`, `LICENSES/inventory.tsv` (updated credit digest) and this record document the integration. ChatGPT adapted existing HOS components under the prior terms; no game catalog, executable manifest or third-party ECS was imported. The core has no package dependencies. Compare both license texts with Legion before distribution. Wiki publication is separate.

## Illustrated runtime documentation

Bryan Maynard requested a warm, evidence-led teaching voice and illustrated guides. ChatGPT extends the existing HOS integration documentation at `78bfd5d` in `AGENTS.md`, `README.md`, `ARCHITECTURE.md` (kernel tour and adapter contract), `LICENSES/inventory.tsv` and this record. Companion edits to existing HOS wiki pages `Home.md`, `UART-interrupts-and-idle.md` and `Legion-and-HOS.md` start at `8b8888d`. Original prose and diagrams based on the HOS interrupt, scheduler, UART and ECS sources and tests, including the documented tutorial lineage; retain [upstream credits](THIRD_PARTY.md). Existing HOS documentation terms apply as recorded in `LICENSING.md`; no new software, imported content, licensing decision, distribution or changed grant. Wiki publication is separate.

## HOS as a world host

Bryan Maynard set the long-term goal of a native host for persistent worlds across diverse bare-metal hardware. ChatGPT extended the existing HOS integration documentation from `6343e09` in `AGENTS.md` and `PROVENANCE.md` and the companion wiki from `a01d6a7` in `Legion-and-HOS.md`. Original roadmap and host design notes under the current documentation terms in `LICENSING.md`; no imported material, driver, new permission or changed grant.

## Resuming kernel work

Bryan Maynard requested a small, verifiable handoff across sessions. ChatGPT extended the existing HOS integration documentation at `6bbb018`: `AGENTS.md` points to `CONTINUITY.md`, `LICENSES/inventory.tsv` registers that guide and `PROVENANCE.md` records the review. Original guidance from the HOS status, architecture and Phase 23 dependency decision. Existing documentation terms in `LICENSING.md` and upstream notices remain unchanged. No outside material, personal records, executable behavior, pin change, new component or release permission.

## Permissive HOS policy

2026-12-24: Bryan Maynard retired the prospective noncommercial / separate commercial model for HOS. Keep MIT OR Apache-2.0 for cleared HOS software, including future additions, to the extent authorized by the relevant rightsholders. No component had opted in; no grant changes. Retain the prior history, third-party exceptions and independent component review. This decision does not apply to other projects.

Ada (ChatGPT) updated existing policy and review infrastructure from `0126d0a`: `AGENTS.md`, `CONTRIBUTING.md`, `LICENSING.md`, `README.md`, `PROVENANCE.md`, `tests/licensing.py`, `LICENSES/inventory.tsv`. Removed the unused reference `LICENSES/PolyForm-Noncommercial-1.0.0.txt` and its pin, not an applicable notice. No new component or third-party material. External wiki and release guidance still need review.

## Pi 3B+ local development image

Bryan Maynard approved an Etcher-ready serial-echo image with explicit firmware preparation. Ada (ChatGPT) extends the HOS build and test integration at `290724d` in `Makefile`, `tools/sd_image.py`, `tests/sd_image_test.py`, `README.md`, `CONTINUITY.md`, `LICENSES/inventory.tsv` and this record. Original HOS-only packaging and checks, not a standalone filesystem library, kernel change or new grant. Existing MIT OR Apache-2.0 software scope and notices apply to these extensions to the extent authorized. References: Microsoft FAT specification (FAT32 BPB, FSInfo, directories), Raspberry Pi [boot settings](https://github.com/raspberrypi/documentation/tree/691dd2728542b8fe9942d92e195616a04547ee27/documentation/asciidoc/computers/config_txt), no imported implementation.

Local inputs and mixed output only, not source inventory or release files. `target/firmware/<revision>/` caches the exact [upstream boot files](https://github.com/raspberrypi/firmware/tree/9e4cd2592a1012a79b70e1abe6ed71953c4a0c37/boot) pinned by name and SHA-256 in the helper. `bootcode.bin`, `start.elf`, `fixup.dat`: unmodified Broadcom / Raspberry Pi (Trading) Ltd binaries for Pi use under `LICENCE.broadcom`. `bcm2710-rpi-3-b-plus.dtb` and `overlays/disable-bt.dtbo`: unmodified Linux project device data, GPL per [upstream](https://github.com/raspberrypi/firmware/blob/9e4cd2592a1012a79b70e1abe6ed71953c4a0c37/README.md), `COPYING.linux`; upstream `extra/git_hash` points to [Linux sources](https://github.com/raspberrypi/linux/tree/303cc1dea26799eb7e81fc76d40779d8239eb01f). Retain both texts and HOS notices beside `target/sd/rpi3/<digest>/hos-rpi3.img` with `manifest.json` and `hos-rpi3.img.sha256`. Do not distribute: verify corresponding sources, notices, rights and combined obligations separately before any sharing. External wiki and release updates pending.

## Physical serial checkpoint

Bryan Maynard ran the Pi 3B+ setup and approved recording the observation. Ada (ChatGPT) extended existing HOS documentation at `b9fc6a0` in `README.md`, `AGENTS.md`, `CONTINUITY.md` and `PROVENANCE.md` from serial observations and inspection of the pinned boot input. No imported material, inventory paths, software or rights changes. Public wiki update pending.

## Physical echo checks

Bryan Maynard approved exercising the connected Pi 3B+ echo image and automating host measurements. Ada (ChatGPT) extended the HOS serial integration at `c1c34be`: `tools/hardware.py` uses `tools/uart.py` for the existing HOS-only protocol, `tools/test_uart.py` exercises it on disposable terminals, `Makefile` keeps device access opt-in. `README.md`, `CONTINUITY.md`, `LICENSES/inventory.tsv` and this record cover the procedure and evidence. Original additions under the existing MIT OR Apache-2.0 integration terms to the extent authorized, no third-party implementation, new component or changed grants. External wiki update pending.

## Physical diagnostics design

At Bryan Maynard’s request Ada (ChatGPT) extended the existing documentation at `b5687d4` in `ARCHITECTURE.md`, `CONTINUITY.md` and `PROVENANCE.md`. Original proposal based on the inventoried kernel, its local packaged echo image and observed serial results. No imported material, software, new inventory paths or changed grants. No implementation or physical validation of the proposal yet. External wiki update pending.

## Handoff evidence

Bryan Maynard approved the bounded observation design. Ada (ChatGPT) extended existing memory discovery, kernel entry and validation at `c811321` in `src/memory.rs`, `src/memory/physical.rs`, `src/memory/fdt.rs`, `src/main.rs`, `Cargo.toml`, `build.rs`, `Makefile`, `tests/boot.py`, `tests/bsp_diagnostics.py`, `ARCHITECTURE.md`, `README.md`, `CONTINUITY.md` and `PROVENANCE.md`. Original diagnostic changes under the existing MIT OR Apache-2.0 terms to the extent authorized; preserve Andre Richter and tutorial notices. No new licensable component, imported material or new tracked paths. Generated QEMU fixtures stay under `target/`; external wiki updates pending.

## One-shot UART trial

Bryan Maynard approved separate, bounded UART instrumentation. Ada (ChatGPT) extended HOS runtime and PL011 diagnostics at `8244d33`: `src/runtime/trial.rs`, `src/runtime.rs`, `src/bsp/device_driver/uart_rx.rs`, `src/bsp/device_driver/uart_tx.rs`, `src/bsp/device_driver/bcm/bcm2xxx_pl011_uart.rs`, `src/bsp/raspberrypi/driver.rs`, `Cargo.toml`, `build.rs`, `Makefile`, `tests/unit.rs`, `tests/boot.py`, `tests/bsp_diagnostics.py`, `README.md`, `ARCHITECTURE.md`, `CONTINUITY.md`, `LICENSES/inventory.tsv` and this record. Original extensions under existing MIT OR Apache-2.0 scope to the extent authorized; keep tutorial notices. PL011 register meanings per the driver's existing Arm DDI 0183G reference. No external implementation or new grant; local test images only. Wiki update pending.

## Diagnostic disk selection

Ada (ChatGPT), at Bryan Maynard’s request, extended existing Pi 3B+ packaging at `1dc07ab` in `Makefile`, `tools/sd_image.py`, `tests/sd_image_test.py`, `tests/boot.py`, `README.md`, `CONTINUITY.md` and `PROVENANCE.md`. Original HOS integration under existing MIT OR Apache-2.0 scope to the extent authorized, no new source paths or dependencies. Local `target/sd/rpi3/<mode>/<digest>/hos-rpi3-<mode>.img` bundles (`handoff`, `uart_trial`) have the same pinned third-party inputs, notices, checksum and distribution restrictions as the [development disk](#pi-3b-local-development-image). Only the HOS kernel and bundle metadata selection change. External wiki pending.

## Physical handoff observation

Bryan Maynard operated the Pi 3B+ and authorized recording physical tests. Ada (ChatGPT) extended `CONTINUITY.md` and `PROVENANCE.md` at `46a456e` from the receive-only handoff capture and existing parser. Existing documentation terms, no new paths or third-party material. External wiki update pending.

## Following the unplaced request

Bryan Maynard approved continued diagnostic investigation, not a placement policy. Ada (ChatGPT) extends the existing HOS handoff parser, report and checks at `cabc69b` in `src/memory/fdt.rs`, `src/memory.rs`, `Makefile`, `tests/boot.py`, `ARCHITECTURE.md`, `README.md`, `CONTINUITY.md` and `PROVENANCE.md`. Original changes based on the existing parser and Pi observation under the existing MIT OR Apache-2.0 scope to the extent authorized. Keep Andre Richter and tutorial credits. No imported implementation, new inventory paths, dependencies or license boundary. Local fixtures and diagnostic disk retain the packaging limits above. External wiki pending.

## Physical replay observation

Bryan Maynard operated the Pi 3B+ for the receive-only test of `8d4089f`. Ada (ChatGPT) recorded the observed handoff and its limits in existing `CONTINUITY.md`, `README.md` and `PROVENANCE.md`. Existing documentation terms and inventory entries retained; no imported material, new component or grant. External wiki pending.

## Dynamic reservation policy review

Bryan Maynard requested investigation. Ada (ChatGPT) extended existing documentation at `74426c1` in `ARCHITECTURE.md`, `CONTINUITY.md` and `PROVENANCE.md`. Original proposal and frame arithmetic from the physical replay and local HOS sources. References only: DTSpec v0.4 §3.5, devicetree.org reserved-memory and shared-dma-pool schemas, pinned Pi firmware overlay README and corresponding Linux revision `303cc1de` (`cma-overlay.dts`, `drivers/of/of_reserved_mem.c`, `kernel/dma/contiguous.c`). No implementation copied, new paths, changed terms or authorization to deploy. External wiki pending.

## Bounded physical memory trial

Bryan Maynard approved the D5.2 placement proposal and physical frame experiment. Ada (ChatGPT) extends existing HOS memory discovery, kernel and test integration at `0e44075` in `src/memory/fdt.rs`, `src/memory/physical.rs`, `src/memory.rs`, `src/main.rs`, `Cargo.toml`, `build.rs`, `Makefile`, `tests/boot.py`, `tests/bsp_diagnostics.py`, `ARCHITECTURE.md`, `README.md`, `CONTINUITY.md` and `PROVENANCE.md`. Original implementation from the HOS sources, physical observation and binding review above, not adapted Linux code. Existing MIT OR Apache-2.0 scope to the extent authorized; preserve tutorial, Andre Richter and Bryan Maynard notices. No new independent component, dependency, tracked path or grant. Generated fixtures under `target/` for local validation only. External wiki pending.

## Physical frame disk

Under Bryan Maynard’s approval for the physical experiment, Ada (ChatGPT) extended existing Pi 3B+ packaging at `4e3085c` in `Makefile`, `tools/sd_image.py`, `tests/sd_image_test.py`, `README.md`, `CONTINUITY.md` and `PROVENANCE.md`. Original HOS integration under existing MIT OR Apache-2.0 scope to the extent authorized. No new inventory paths, third-party implementation or grant. The local `target/sd/rpi3/frame_trial/<digest>/hos-rpi3-frame_trial.img` uses the same pinned inputs, notices and restrictions as the [development disk](#pi-3b-local-development-image); do not distribute. External wiki pending.

## Physical frame observation

Bryan Maynard operated the Pi 3B+ for the approved cold boot of the `f235b24` trial disk. Ada (ChatGPT) recorded receive-only serial evidence and checked frame arithmetic in existing `CONTINUITY.md`, `README.md` and `PROVENANCE.md`. Existing documentation terms and inventory retained. No new material from third parties, software change or grant. External wiki pending.

## Frame trial repeats

Bryan Maynard requested repeatability checks. Ada (ChatGPT) extended existing `README.md`, `CONTINUITY.md` and `PROVENANCE.md` at `92f8e57` with two further operator-cued Pi 3B+ serial captures and their limits. Existing documentation terms, no new paths, external material or changed grants. Wiki pending.

## Frame exhaustion and recovery trial

Bryan Maynard requested continued allocator stress investigation. Ada (ChatGPT) extends the existing frame trial and its packaging at `13772e7` in `Cargo.toml`, `src/memory.rs`, `src/memory/physical.rs`, `Makefile`, `tests/boot.py`, `tests/bsp_diagnostics.py`, `tools/sd_image.py`, `tests/sd_image_test.py`, `README.md`, `ARCHITECTURE.md`, `CONTINUITY.md` and `PROVENANCE.md`. Original HOS integration under the existing MIT OR Apache-2.0 scope to the extent authorized; preserve tutorial and source notices. No new component, grant, dependency or tracked path. Local `target/sd/rpi3/frame_stress/<digest>/hos-rpi3-frame_stress.img` retains the same pinned inputs, notices and distribution restrictions as the [development disk](#pi-3b-local-development-image). External wiki pending.

## Physical stress observation

Bryan Maynard operated the Pi 3B+ for the `5db2bcd` stress boot. Ada (ChatGPT) recorded the receive-only serial result and checked frame accounting in existing `CONTINUITY.md`, `README.md` and `PROVENANCE.md`. Existing documentation terms and inventory retained; no software change, new component, imported material or grant. External wiki pending.

## Before distributing

Ship the relevant source and runtime notices alongside the raw image, not just in a Git checkout: [MIT](LICENSE-MIT), [Apache-2.0](LICENSE-APACHE), [third-party credits](THIRD_PARTY.md), and [compiler-builtins terms](LICENSES/Rust-compiler-builtins.txt). Preserve the notices in source distributions. Refresh the inventory for any new version, toolchain, bundled firmware, board files, SDK or host tools. No firmware, physical device, third-party chainloader, or commercial bundle was audited. LTO can obscure origins. Do not treat these checks as an exhaustive license scan or as authority to relicense the tree.

At 9907008 Mira (ChatGPT) extended README.md, AGENTS.md and PROVENANCE.md with Bryan Maynard’s runtime vision. Companion wiki Legion-and-HOS.md at cfdbcbf carries the same original clarification. Existing documentation only; no change to licensing, code, pin or hardware evidence.
