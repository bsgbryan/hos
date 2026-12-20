# Welcome!

Hello there and welcome to HOS, thank you for stopping by!

Head over to the [Wiki](https://github.com/bsgbryan/hos/wiki) for info and/or if you're interested in contributing!

# Status

HOS runs a cooperative, tickless scheduler on core 0 and three independently sleeping workers on cores 1–3. The Pi 3 and 4 images have been tested in QEMU, not yet on physical boards. `make qemu` starts native QEMU (Pi 3 by default; add `BSP=rpi4` for Pi 4).

[Block storage](src/block.rs) supports asynchronous RAM and SD sector transfers. `make test_block` exercises a disposable QEMU image and missing media. Normal boot leaves the slot untouched. The SD driver targets QEMU’s primary SDHCI routing, not physical pin, power or clock setup. Hot swapping is not supported.

[HOSFS v2](src/fs.rs) supports 30 entries, files up to 8 KiB, offset I/O, append and redundant directory snapshots. It uses the first 128 sectors on SD or 16 on RAM. V1 mounts read-only; export files before reformatting. `make test_fs` checks persistence, corruption and interrupted writes on disposable QEMU images. Normal boot never formats or mounts a device.

The [headless ECS](src/ecs.rs) runs explicitly requested simulation ticks on core 0. `make test_ecs` exercises ordered systems, deferred changes and worker submissions. Normal boot starts with an empty world and no periodic wakeups.

`make sim` runs the [headless simulation](src/sim.rs) in QEMU. Use `g` to start/resume, `wasd` to queue one movement per key, `p` to pause and clear input, `r` to reset, and `?` for tick, position (256 units per tile) and rejected input count. The simulation runs at 50 Hz, starts stopped and records up to 512 ticks. The normal image still just echoes UART. `make test_sim` checks timed movement, replay and HOSFS save/restore on a disposable SD image; interactive mode does not touch storage.

`make graphics` opens a QEMU window for the same simulation. Use **the terminal**, not the display window, for the keys above. Add `BSP=rpi4` for Pi 4. The gold pause bars turn into a green play arrow when running. Walls follow the collision map; gravel and grass are walkable. The [native software renderer](src/graphics.rs) uses [Kenney](https://www.kenney.nl/)'s Micro Roguelike 1.4 sprites (CC0). `make graphics_image` builds without launching QEMU. `make test_graphics` checks the actual display headlessly and leaves `target/graphics/<BSP>/screen.ppm` for inspection.

## How graphics works

- The graphical image alone negotiates 768×624 RGB32 through the [VideoCore mailbox](src/display.rs) before enabling caches. It requires the QEMU VideoCore reservation in the top 64 MiB of the low GiB. The kernel checks the returned address, stride and allocation against RAM and MMIO before installing non-executable Device mappings. An unsupported response stops graphical boot with a UART diagnostic. No physical board has been validated.
- Core 0 draws 32×24 eight-pixel tiles and a 16-pixel control strip into a 208 KiB logical buffer, then expands pixels 3× without interpolation. Initial work is split across scheduler turns (one tile row, the HUD/player, or one scanline per turn). Simulation ticks publish only position and play state. If updates arrive during presentation, the renderer finishes that snapshot and then uses the latest one.
- A full frame costs 479,232 pixel stores. After initialization, two 8×8 player regions and one status region cost at most 1,728 stores per change. Unchanged views need none. A single scanout avoids a second physical buffer and firmware calls per frame, but does not guarantee tear-free presentation. These are work limits, not hardware timings.
- `python3 tools/kenney.py` regenerates the indexed atlas from the packed color PNG; `--check` verifies it without writing. Python is a host tool, not part of the kernel.

# Documentation

## Kernel

- [Multicore execution](https://github.com/bsgbryan/hos/wiki/Multicore-execution)
- [Inter-core communication](https://github.com/bsgbryan/hos/wiki/Inter-core-communication)
- [Memory management](https://github.com/bsgbryan/hos/wiki/Memory-management)
- [Cooperative tasks](https://github.com/bsgbryan/hos/wiki/Cooperative-tasks)
- [Tickless time and deadlines](https://github.com/bsgbryan/hos/wiki/Tickless-time-and-deadlines)

## Serial I/O

- [Asynchronous UART writes](https://github.com/bsgbryan/hos/wiki/Asynchronous-UART-writes)
- [UART interrupts and idle](https://github.com/bsgbryan/hos/wiki/UART-interrupts-and-idle)

## Development and testing

- [Native development tools](https://github.com/bsgbryan/hos/wiki/Native-development-tools)
- [Editor and Cargo checks](https://github.com/bsgbryan/hos/wiki/Editor-and-Cargo-checks)
- [Boot validation](https://github.com/bsgbryan/hos/wiki/Boot-validation)
- [Physical UART smoke test (pending)](https://github.com/bsgbryan/hos/wiki/Physical-UART-smoke-test-%28pending%29)

# Licensing and contributions

The current HOS kernel remains available under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), including for commercial use. The noncommercial policy is for separately approved future components only. Read the [licensing boundaries](LICENSING.md) and [contribution policy](CONTRIBUTING.md) before submitting work.

# Credit

Thank you to **[Kenney](https://www.kenney.nl/)** for [Micro Roguelike 1.4](assets/kenney_micro-roguelike/License.txt), the CC0 art used in the graphical simulation. See [asset provenance](THIRD_PARTY.md#micro-roguelike-artwork).

Thank you to **Andre Richter**, the **Rust Raspberry Pi OS Tutorials contributors**, and **RusPiRo**. Their work helped Bryan Maynard get HOS running on Raspberry Pi. Building our own implementations does not erase that history. See [people, source origins and license notices](THIRD_PARTY.md).

The native build and UART tools replace tutorial-derived Make, Docker, formatting, Ruby test and serial tooling, preserving the chainloader protocol. Historical notices for the removed tools (MIT OR Apache-2.0): Copyright (c) 2019-2023 Andre Richter <andre.o.richter@gmail.com> (test harness), Copyright (c) 2021-2023 Andre Richter <andre.o.richter@gmail.com> (boot test), Copyright (c) 2020-2022 Andre Richter <andre.o.richter@gmail.com> (serial tools and progress patch). The historical path and contributor record remains in `THIRD_PARTY.md`.
