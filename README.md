# Welcome!

**The vision: HOS is a bare-metal runtime for Legion.** Frea is its browser counterpart. The same world should remember a crossing whether a Pi shows it or a browser does. Today HOS uses the pinned Legion core; the default kernel echoes serial input. A full world host remains a goal.

If you’ve ever pressed a key and wondered how a sleeping computer knows you’re there, welcome. We built a little operating system where you can follow the answer all the way from the hardware interrupt to the letter coming back to your terminal.

[Follow one keypress through HOS](ARCHITECTURE.md), or [walk into the village](#play-the-village-desktop) if you’d rather start by playing.

Head over to the [Wiki](https://github.com/bsgbryan/hos/wiki) for info and/or if you're interested in contributing!

# Status

HOS runs a cooperative, tickless scheduler on core 0 and three independently sleeping workers on cores 1–3. The Pi 3 and 4 images have been tested in QEMU. [Physical Pi 3B+ tests](CONTINUITY.md#physical-pi-3b-boot) demonstrated two-way echo with an intermittent serial timeout. The ordinary kernel rejects the board’s unplaced 64 MiB pool. On three physical boots the opt-in [frame trial](#can-we-lend-one-frame-safely) placed it, reported 882.25 MiB free and verified writes, reads and reuse of one 64 KiB frame. A separate [physical stress boot](CONTINUITY.md#physical-frame-stress--5db2bcd-2026-12-24) exhausted the allocator twice and returned all 14,111 available frames. Pi 4 hardware remains unverified. `make qemu` starts native QEMU (Pi 3 by default; add `BSP=rpi4` for Pi 4).

[Block storage](src/block.rs) supports asynchronous RAM and SD sector transfers. `make test_block` exercises a disposable QEMU image and missing media. Normal boot leaves the slot untouched. The SD driver targets QEMU’s primary SDHCI routing, not physical pin, power or clock setup. Hot swapping is not supported.

[HOSFS v2](src/fs.rs) supports 30 entries, files up to 8 KiB, offset I/O, append and redundant directory snapshots. It uses the first 128 sectors on SD or 16 on RAM. V1 mounts read-only; export files before reformatting. `make test_fs` checks persistence, corruption and interrupted writes on disposable QEMU images. Normal boot never formats or mounts a device.

The [HOS adapter](src/ecs.rs) runs the native [Legion v0.1.0 core](https://github.com/bsgbryan/legion/tree/58e3a396032e735eb9a30bcf1e20c832aaa27181) on core 0 only when a simulation tick or structural command is requested. HOS owns the queue and wakeups. Legion owns typed storage, queries and deferred changes. The adapter resumes pending work before accepting another request. `make test_ecs` exercises ordered systems, deferred changes and worker submissions. Normal boot starts with an empty world and no periodic wakeups.

`make sim` runs the [headless simulation](src/sim.rs) in QEMU. Use `g` to start/resume, `wasd` to queue one movement per key, `p` to pause and clear input, `r` to reset, and `?` for tick, position (256 units per tile) and rejected input count. The simulation runs at 50 Hz, starts stopped and records up to 512 ticks. The normal image still just echoes UART. `make test_sim` checks timed movement, replay and HOSFS save/restore on a disposable SD image; interactive mode does not touch storage.

`make graphics` opens a QEMU window for the same simulation. Use **the terminal**, not the display window, for the keys above. Add `BSP=rpi4` for Pi 4. The gold pause bars turn into a green play arrow when running. Walls follow the collision map; gravel and grass are walkable. The [native software renderer](src/graphics.rs) uses [Kenney](https://www.kenney.nl/)'s Micro Roguelike 1.4 sprites (CC0). `make graphics_image` builds without launching QEMU. `make test_graphics` checks the actual display headlessly and leaves `target/graphics/<BSP>/screen.ppm` for inspection.

## Play the village desktop

Run `make desktop` for Pi 3 or `make desktop BSP=rpi4` for Pi 4. Type in the **launching terminal**. New sessions start at the Library. Use `wasd` to walk between doors, `e` to enter and `q` to return to the same door without rebooting.

| Door | What happens inside |
| --- | --- |
| Top left: Library | Browse the shared disk read-only. Press `eeee` to read the demo book. |
| Top right: Workshop | Manage files and edit text. `q` and `Q` stay literal in names and drafts. Finish or cancel prompts first; save with Ctrl-S or discard with Esc then `Y`. |
| Bottom left: Arcade | Press `g` to play or resume. Returning home pauses the game and clears queued movement. `k` saves and `l` loads `/quest`, reserved from Workshop changes. |
| Center: Settings | Press `c` from any village door, then `e`. Change the village palette, opening behavior and session persistence. |
| Bottom right: Observatory | Inspect online cores, uptime, timer frequency, 64 KiB frame usage and UART activity. Press `a` to toggle Applications or `r` to return to freshly sampled counters. There is no polling timer. |

Try `de`, type `fNote` then Enter, and press `eei` to write. After Ctrl-S, `qae` takes you to the Library to read the result. The desktop writes to `saves/<BSP>/village.img`, created only when absent. Back it up with QEMU stopped. Do not swap media or share a writable image. The first 128 sectors hold HOSFS; a marker in sector 128 identifies the village disk for Arcade saves. The desktop never formats failed mounts. The standalone `make explorer`, `make workshop` and `make adventure` targets retain their own media and controls.

### Switching applications

`q` suspends Arcade in memory; re-enter and press `g` to continue. `Q` (or **End game** in Actions) ends that game without touching `/quest`. In either browser, `q` keeps a bookmark if Remember session is on; `Q` clears that browser's bookmark. Neither key bypasses an editor prompt. Settings and Observatory simply return home.

Try `seqdea` from the Library door: enter Arcade, suspend it, then inspect Applications in the Observatory. Each row shows a lifecycle state and **declared** services, not current usage. Ready apps can start fresh, suspended apps retain a game or bookmark, and only one app is active. Starting and stopping cover asynchronous work. A failed mount returns home with a diagnostic; press `e` to retry or walk to another door. An unavailable app could not initialize this boot. Launch and failure counts reset on reboot.

A static registry keeps the existing door numbers and restricts Library to reads, Workshop to checked edits, Arcade to checkpoints and game time, Observatory to counters and Settings to preferences. These are cooperative checks in one linked kernel, not dynamic loading or process isolation. One console task routes events to the foreground app and reuses the browser and game worlds. Only held input or a playing game needs a desktop alarm.

Session writes wait until the browser unmounts or the checkpoint finishes. A failed browser unmount keeps ownership for a retry; a failed checkpoint unmount locks storage until reboot rather than risk a conflicting write. The Observatory shows that lock separately from declared capabilities. The renderer shares one 256×208 canvas and writes at most 2,304 physical pixels per turn. `make desktop_image` builds `target/desktop/<BSP>/kernel8.img` with the Kenney CC0 notice and does not create a disk. `make test_desktop` exercises the real QEMU display, serial input and disposable disks. Physical board validation remains pending.

### Use the desktop like a controller

The desktop accepts controller actions through the **UART terminal**. Use the number row, not a terminal-specific keypad escape sequence. No USB or GPIO gamepad driver is required or included. Existing letter shortcuts and standalone images keep their behavior.

| Button | Action |
| --- | --- |
| `8` `2` `4` `6` | Up, down, left, right. Use `8` and `2` to move through action menus. |
| `1` | Confirm, enter, inspect or interact. In Settings this opens the action list; in the Observatory it samples the counters. |
| `3` | Back: close a menu or reader, move up a directory, or leave an application. |
| `5` | Secondary: select the Settings door from home, show browser actions, refresh counters or play in Arcade. |
| `0` | Show or hide the current action menu. Opening it pauses Arcade and clears queued moves. Choose Play to resume. |

Try `61021` from the Library door with default settings on a fresh disk. This walks to the Workshop, enters it, opens Actions, selects New file and opens the on-screen keyboard. Press `1615` to name the file `ab` and finish. Press `1101` to open it and choose Edit text, then `1615` to type and save `ab`. Menus adapt to the selected item, clipboard and write permissions. Delete and discard start on **Cancel**; explicitly select Yes to proceed.

On the keyboard, navigate with `8246`, pick with Confirm, erase with Back and finish with `5` (submit a name or save a draft). `Aa` switches between lowercase/digits and uppercase/symbols. `SPC`, `Ret` and `Tab` insert whitespace; `Lft`, `Rgt`, `Beg` and `End` move the draft cursor. `Esc` cancels a name or requests discard confirmation. Filename restrictions still apply. `0` hides the keyboard for literal typing; **Ctrl-G** brings it back. Prompts opened by letter shortcuts accept digits literally until Ctrl-G is pressed.

Uppercase `W`, `S`, `A` and `D` simulate a directional hold outside literal text entry. A press moves once, then repeats up to five times after a one-third-second delay at 10 Hz. `!` or any new input cancels the previous hold. The scheduler uses one deadline, emits at most one repeat per turn and skips missed intervals instead of replaying a backlog. No ongoing polling is needed when the hold expires.

### Remember a desktop session

Press `ce` from the village to enter Settings, then use lowercase keys:

| Key | Effect |
| --- | --- |
| `p` | Toggle **Remember session**. Off by default so browsing alone does not write to existing village disks. |
| `t` | Switch between normal and bright village colors. |
| `i` | Toggle **Quick Open**: `e` opens a shelf directly instead of showing the action menu first. |
| `z` | Swap the Confirm and Back buttons (`1` and `3`). The menu also offers this setting. |
| `x` | Clear both browser bookmarks without deleting documents or resetting preferences. |
| `q` | Return to the center door. From there `a` or `w` selects Library, `d` Workshop, and `s` Arcade. |

Try `ceptiqa`, then `eeedq`: this enables all three options, opens the Library book, advances to page two and returns home. Wait for the village to reappear before stopping QEMU. On the next boot, press `e` to reopen the book on page two.

Remember session saves the selected door and preferences automatically, including the button swap. Existing v0.30 records use the default mapping. A swapped record uses a previously reserved flag; older builds may fall back to the preceding snapshot. Back up the disk before downgrading. Leave a browser with `q` to bookmark its directory, selection and open page. Library and Workshop have separate bookmarks. The browser matches exact paths, not file identities: a replacement with the same name may open. Missing directories fall back to root, missing selections to the room, and shorter documents to their last page. Restoring a reader never starts an edit. Drafts, clipboard contents and game state are not session data; use `k` in Arcade for game saves.

The desktop reads the marker and two session sectors once at startup. On a marked disk, sectors **129 and 130** alternate one 512-byte record per changed snapshot, outside HOSFS and its marker. Each record has a version, generation and corruption checksum. The newest valid record wins; if neither is valid, the desktop starts with defaults. A missing marker, unrecognized sector format, exhausted generation or storage failure leaves session changes in memory only (`RAM ONLY` in Settings). Disabling persistence writes a disabled record; local palette and input settings last until reboot. Clearing or disabling is **not secure erasure**: the previous bank can still hold paths and may be recovered if the latest record is damaged. Checksums detect accidental damage, not malicious changes. These recovery checks do not establish physical SD power-loss guarantees.

## Explore HOSFS as a library

Run `make explorer` for Pi 3 or `make explorer BSP=rpi4` for Pi 4. Type in the launching **terminal**, not the QEMU window. Press `eeee` from the starting room to enter `Guides` and read `Book.txt`, *A Lantern for the Index*.

| Key | In a room | In the reader |
| --- | --- | --- |
| `w` `a` `s` `d` | Move up, left, down or right | `w`/`a` previous page, `s`/`d` next page |
| `e` | Show the action, then press again to enter a door or open a chest | — |
| `b` | Cancel the action or return to the parent room | Close the file |
| `r` | Refresh the directory or retry a failed mount | — |

Each room shows a real directory. The 6×5 grid fits all 30 HOSFS entries. Focus an object to see its case-sensitive name, type and byte size. Paths can span 95 bytes. The [reader](apps/explorer/src/reader.rs) copies up to 8 KiB and releases the file before you start paging. It wraps ASCII at 40 columns, shows 16 lines at a time and accepts tabs, LF and CRLF. Other control bytes or non-ASCII data switch the whole file to a hex preview. Try `Pixels.bin` or compare `Maps/Star.txt` and `Maps/star.txt`.

By default the [demo generator](tools/library_disk.py) creates a sparse 32 MiB image at `target/explorer/<BSP>/library.img` without replacing existing files. It needs hard-link support. To browse an existing raw HOSFS image instead, run `make explorer LIBRARY=/absolute/path/to/library.img`. Keep your own images outside `target/`, which `make clean` removes. `make explorer_image` builds the kernel without creating a disk.

In `make explorer`, the [browser](apps/explorer/src/explorer.rs) permits only mounting, querying space, listing, opening read-only and reading. It never formats invalid media. QEMU's SD model rejects read-only drives, so the interactive command also redirects writes to a temporary snapshot. Refresh checks the mounted service's generation before and after listing and keeps the last complete room if it changes. It does not rescan physical media or support hot swapping.

The [console](src/runtime/explorer.rs) issues one asynchronous request at a time. The [renderer](apps/explorer/src/library.rs) writes at most 2,304 physical pixels per scheduler turn and none when settled. `make test_explorer` checks complete QEMU screens and compares disposable images byte for byte, including runs **without** the snapshot so accidental writes cannot hide behind it.

## Write files in the workshop

Run `make workshop` or `make workshop BSP=rpi4`. This **writes immediately** to a separate demo volume, `saves/<BSP>/library.img`, created only if absent and retained across `make clean`. It does not use `LIBRARY`, the read-only demo or the adventure disk. Back up this image with QEMU stopped. Never attach it to another writer. `make workshop_image` builds without creating a disk. `make test_workshop` only uses temporary media.

Try `nDesk` then Enter, `ee` to enter, `fNote.txt` then Enter, `eei` to edit, and Ctrl-S to save. The footer shows free bytes. The same room navigation works as in the read-only browser.

| Keys | Action |
| --- | --- |
| `n` / `f` | Create an empty directory / file, even in an empty room |
| `t` | Rename the selection in place |
| `c` / `m` | Carry a file to copy / a file or directory to move. Navigate, press `v`, then type the destination basename. Esc cancels carrying. |
| Enter / Esc | Confirm / cancel a name. Use 1–20 ASCII letters, digits, dots, `_` or `-`, excluding `.` and `..`. No overwrite. Backspace or cancel after a rejected character. |
| `x` then uppercase `Y` | Delete the selected file or empty directory. Any other answer cancels. A seal protects content, not the name or deletion. |
| `i` in a text preview | Edit at the end. Binary and sealed contents cannot be edited. |
| Ctrl-A / Ctrl-E, Ctrl-B / Ctrl-F | Start / end of file, previous / next character |
| Backspace, Enter, Tab | Delete before the cursor, insert LF, insert tab |
| Ctrl-S / Esc then uppercase `Y` | Save / discard. Other answers resume editing. Failed saves keep the draft in RAM, not across restarts. After an uncertain disk write, follow the prompts to remount and retry explicitly. |

HOSFS v1 stays read-only. A stale generation rejects the change rather than overwriting a different selection. Re-listing after a change clears the clipboard. Directory moves keep descendants together and reject cycles or paths beyond 95 bytes. A copy verifies the original and writes an independent extent before publishing the new entry, preserving any seal. Copies and replacements need a contiguous free run, not just enough total space. The same two-bank recovery and ordered-sector assumptions as [HOSFS](src/fs.rs) apply; no physical power-loss guarantee. The editor reuses the reader's 8 KiB buffer and scans at most that file per key.

## Play the adventure

Run `make adventure` for Pi 3 or `make adventure BSP=rpi4` for Pi 4. Type in the launching **terminal**. Press `g` to play, then `e` to ask the guide for a hint. Bring the treasure back to the guide and look for two missing patrols. [Kenney's Micro Roguelike 1.4](THIRD_PARTY.md#micro-roguelike-artwork) provides the CC0 sprites.

| Keys | Action |
| --- | --- |
| `wasd` | Move one tile per key. Bumping an obstacle turns the facing marker. |
| `e` | Interact with the facing neighbor, then check north, east, south and west. With nobody and nothing nearby, drink a potion if hurt. |
| `g` / `p` | Play or pause. Pause clears the 16-action queue. |
| `k` / `l` | Save or load. Both pause and clear the queue. Wait for the result, then press `g`. |
| `r` / `?` | Restart the expedition without deleting the save, or report location, HP and the current hint. |

Each orange thorn tile costs one heart **on entry**. At zero hearts you return to camp and lose unsaved progress. First contact with each patrol heals you. The three-slot pack holds up to two potions and a quest item. A full action queue rejects the newest action. Inputs while storage is busy are echoed but do not change the world.

**Save data:** Make creates `saves/<BSP>/quest.img` once, outside `target/` so `make clean` preserves it. Back up the image with QEMU stopped. The first explicit save initializes HOSFS only on a specially marked 32 MiB image with all 128 volume sectors blank. Later saves replace `/quest` on the marked volume. Boot, reset and load never format. Do not attach a real SD card or repurpose this image. The 25-byte `ADV` v1 record is independent of the headless simulation's `SIM` v1 record. Checksums detect damage, not tampering; physical power-loss behavior is untested.

`make adventure_image` builds without running or creating a save disk. `make test_adventure` exercises the UART, screenshots, quest and storage across fresh QEMU processes using only temporary images.

### World and rendering budgets

The [world](apps/adventure/src/adventure.rs) derives terrain, decoration, objects and collision from the same 64×40 map. The ECS holds player pose, health and inventory; saves store logical values and quest flags, not entity handles. The shared 50 Hz clock consumes at most one action per tick. The [renderer](apps/adventure/src/scene.rs) follows the player in four-pixel increments, redraws dirty tiles, and uses bitmap text for hints. The 32×24 viewport can expose partial tiles during scrolling. One turn composes at most a row, draws the overlay, or transfers at most 2,304 physical pixels. A scrolling frame with unchanged HUD transfers 442,368 pixels; a settled paused view transfers none. These are work bounds, not a frame-rate guarantee.

## How graphics works

- All three graphical modes negotiate 768×624 RGB32 through the [VideoCore mailbox](src/display.rs) before enabling caches. They require the QEMU VideoCore reservation in the top 64 MiB of the low GiB. The kernel checks the returned address, stride and allocation against RAM and MMIO before installing non-executable Device mappings. An unsupported response stops graphical boot with a UART diagnostic. No physical board has been validated.
- In the `make graphics` demo, core 0 draws 32×24 eight-pixel tiles and a 16-pixel control strip into a 208 KiB logical buffer, then expands pixels 3× without interpolation. Initial work is split across scheduler turns (one tile row, the HUD/player, or one scanline per turn). Simulation ticks publish only position and play state. If updates arrive during presentation, the renderer finishes that snapshot and then uses the latest one.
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

### Physical echo on macOS

A looped wire can echo a letter. Can it turn a carriage return into a newline? HOS does. **Only run `make test_hardware BSP=rpi3` on a powered Pi 3B+ already running the default echo image.** This opt-in test sends arbitrary binary data, not safe for other consoles or loaders. Confirm the CP2102 port (default `/dev/cu.usbserial-0001`, override `DEV_SERIAL`), close any terminal and use Python 3.11+. USB identity identifies the adapter, not the connected board. With both ends unpowered, connect 3.3 V UART ground to physical pin 6, adapter RX to 8 and TX to 10. Leave USB power disconnected from the header. Use independent Pi power.

The [test](tools/hardware.py) requires initial silence, verifies CR → LF with host translation disabled, checks replies after 10/50/250/1000 ms gaps, sizes around 16 and 32 through 256 bytes and every byte value. It then uses seed 3321, one outstanding request, 10 warmups and 200 samples per size. Times are host write-to-complete-reply (nearest rank); KiB/s counts original payload once, including round trips. A mismatch or one-second timeout fails the run. A further 250 ms diagnostic wait cannot turn a failure into a pass. Record failures, check for stray traffic and restore a quiet echo session before retrying. `make test_tools` uses virtual ports only. See [physical evidence and limitations](CONTINUITY.md#physical-pi-3b-boot).

### A single measured exchange

`make test_uart_trial BSP=rpi3` tests a separate image in QEMU. The guest echoes only 128 bytes, then appends a [U1 counter record](ARCHITECTURE.md#physical-diagnostics) and stops echoing. The test splits the request and checks that the summary waits for the very last byte. **Do not run `test_hardware` against this image.** The normal echo image has no U1 mode.

### Where did memory discovery stop?

Run `make test_handoff BSP=rpi3` with `dtc`, `fdtput` and QEMU installed. A valid tree reports `accepted`. Give it a pool with a size but no placement and expect `unplaced-reservation` followed by an empty inventory, not a guess at free memory. Both cases still echo. Can we see a bank after that pool? `Survey: complete` means a diagnostic replay reached the end with RAM, **not** that the bank is safe to use. A different survey result names the later stopping check. Keep both cursors and the `Memory:` line. See [how the boot report works](ARCHITECTURE.md#physical-diagnostics). These fixtures are not the Pi firmware’s actual handoff.

### Can we lend one frame safely?

`make test_frame_trial BSP=rpi3` runs a separate serial image in QEMU. It reserves one validated 64 MiB pool, checks the live mappings, then writes and reads two words at opposite ends of one ordinary frame. Look for `Frame trial: verified` and echo. A tree with an explicit consumer must instead report `Frame trial: rejected pool-binding | no writes` and zero published frames. See [the bounded trial](ARCHITECTURE.md#d53-set-the-pool-aside-before-lending-a-frame) for limits. Ordinary kernels still reject the unplaced request.

## Pi 3B+ development SD image

What will Etcher see if we give it `kernel8.img`? Only the ARM program. The Pi needs a boot filesystem too. For a **local Pi 3B+ serial-echo experiment only**, use Python 3.11+, the [native toolchain](#development-and-testing) and cached Cargo dependencies. These commands build ordinary files, never write a card:

```sh
make prepare_firmware BSP=rpi3  # explicit HTTPS downloads from Raspberry Pi's GitHub repository
make sd_image BSP=rpi3          # offline; prints the complete disk image path
make test_sd_boot BSP=rpi3      # inspect the files and boot the extracted kernel in QEMU
```

The first step caches seven [pinned files and notices](PROVENANCE.md#pi-3b-local-development-image) in `target/firmware/`. A bad digest stops the build; remove only the named bad cache file and repeat preparation. `make clean` also removes this cache and local bundles. The second step builds an isolated echo kernel, not the loose `kernel8.img`. Look in the printed `target/sd/rpi3/<SHA-256>/` directory for `hos-rpi3.img`, its checksum, `manifest.json` and `notices/`. Run `shasum -a 256 -c hos-rpi3.img.sha256` there. A damaged existing bundle is rejected, not repaired in place; move it aside before rebuilding. **Mixed third-party terms: keep the bundle local.**

The 64 MiB raw disk has a partition table and a 63 MiB FAT32 boot partition at sector 2048 (512-byte sectors). The [builder](tools/sd_image.py) fixes the boot settings for 64-bit UART0 at 48 MHz with Bluetooth disabled. Expect `HOS ready: UART echo` at 921600 baud, 8N1. QEMU's `raspi3b` checks echo after direct kernel loading, **not** Pi firmware, Etcher or physical 3B+ boot. `make test_sd_image` exercises disposable fixtures without network or firmware; six builds and content inspections have a 10-second host regression budget. Try `make sd_image BSP=rpi4` to see the board guard.

For diagnostics, use one of these **instead** of `sd_image` after preparation. The mode and digest are part of the output directory; `manifest.json` names the diagnostic feature. `make test_sd_diagnostics BSP=rpi3` builds all four, verifies their contents and runs their extracted kernels in QEMU without accessing a device.

| Local Pi 3B+ build | Etcher file | First observation |
| --- | --- | --- |
| `make sd_handoff BSP=rpi3` | `hos-rpi3-handoff.img` | Capture `Handoff result:` during boot. Standard echo follows. |
| `make sd_frame_trial BSP=rpi3` | `hos-rpi3-frame_trial.img` | **Automatically writes two words to a leased RAM frame** after successful checks. Capture `Memory:` and both `Frame trial:` records or the rejection. Echo follows. |
| `make sd_frame_stress BSP=rpi3` | `hos-rpi3-frame_stress.img` | **Automatically writes two words per available frame**, then rewrites alternating leases after release and refill. Look for `Frame stress: restored=` and two [intentional allocation failures](ARCHITECTURE.md#what-survives-when-every-other-lease-is-dropped). |
| `make sd_uart_trial BSP=rpi3` | `hos-rpi3-uart_trial.img` | Wait for `HOS trial: U1 ready 128`. Exactly one [measured exchange](#a-single-measured-exchange) per boot, not a console. |

**Flashing erases the selected device.** Confirm the exact spare card and backup first. Select the complete disk in Etcher (`hos-rpi3.img` for plain echo), never `kernel8.img`. Do not format the boot card with HOSFS: its raw sector zero overlaps the partition table. Keep writable demos on separate disposable images.

## Development and testing

The root Cargo workspace defaults to `hos` (the bare-metal kernel). `hos-host-tests` owns the six existing native test harnesses. `make adventure_image` and `make explorer_image` build `hos-adventure` and `hos-explorer` respectively. These are bootable images, not standalone libraries: each compiles the shared kernel entry point with its application enabled. The root features remain available for compatibility. All four members use the same lockfile, edition and version, with one shared Git dependency: the independently maintained HOS ECS extraction, `bsgbryan-legion`. Run `cargo fetch --locked` once with network access to cache the pinned revision; no sibling repository or Wasm runtime is required. `make test_legion` runs the portable tests from that same checkout. Build the kernel with `make kernel BSP=rpi3` and run the native member with `RUSTFLAGS="-D warnings -D linker-messages" cargo test --locked -p hos-host-tests --target host-tuple --features bsp_rpi3`. Substitute `rpi4` in both commands for Pi 4. Do not build the entire workspace for one target: native tests need `std`, while the kernel needs the Pi linker script. `make test_unit` retains the direct rustc harness checks.

- [Native development tools](https://github.com/bsgbryan/hos/wiki/Native-development-tools)
- [Editor and Cargo checks](https://github.com/bsgbryan/hos/wiki/Editor-and-Cargo-checks). Zed uses `make -s -k editor_check BSP=rpi3` on save. It checks the `no_std` kernel on `aarch64-unknown-none-softfloat` and all six Rust test harnesses on Cargo's native `host-tuple`. One Cargo invocation cannot check both on the bare-metal target, which has no `std` or `test` crate. `-k` reports both sets of errors even if one fails. To select Pi 4 in `.zed/settings.json`, change both `bsp_rpi3` and `BSP=rpi3` to their Pi 4 equivalents. Run `make test_unit` to link and execute the host tests.
- [Boot validation](https://github.com/bsgbryan/hos/wiki/Boot-validation)
- [Physical UART smoke test (pending)](https://github.com/bsgbryan/hos/wiki/Physical-UART-smoke-test-%28pending%29)

# Licensing and contributions

HOS is Bryan Maynard's personal project. MayB Games has no ownership or special licensing rights in HOS. The current HOS software, including the adventure and explorer, remains available under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), including for commercial use. Bryan chose the same permissive model for future cleared HOS software, without a separate commercial license. Read the [licensing boundaries](LICENSING.md) and [contribution policy](CONTRIBUTING.md) before submitting work.

Run `make test_licensing` in a Git checkout with Python 3.11+ to check [reviewed paths and notices](LICENSING.md#inventory-review). This also runs with `make test_diagnostics` and `make test`. The [v0.27 review](PROVENANCE.md#v0270-review) identifies candidates for future decisions; it does not relicense the adventure, explorer or other existing code.

# Credit

Thank you to **[Kenney](https://www.kenney.nl/)** for [Micro Roguelike 1.4](assets/kenney_micro-roguelike/License.txt), the CC0 art used in the graphical simulation, adventure, library, workshop and village desktop. See [asset provenance](THIRD_PARTY.md#micro-roguelike-artwork).

Thank you to **Andre Richter**, the **Rust Raspberry Pi OS Tutorials contributors**, and **RusPiRo**. Their work helped Bryan Maynard get HOS running on Raspberry Pi. Building our own implementations does not erase that history. See [people, source origins and license notices](THIRD_PARTY.md).

The native build and UART tools replace tutorial-derived Make, Docker, formatting, Ruby test and serial tooling, preserving the chainloader protocol. Historical notices for the removed tools (MIT OR Apache-2.0): Copyright (c) 2019-2023 Andre Richter <andre.o.richter@gmail.com> (test harness), Copyright (c) 2021-2023 Andre Richter <andre.o.richter@gmail.com> (boot test), Copyright (c) 2020-2022 Andre Richter <andre.o.richter@gmail.com> (serial tools and progress patch). The historical path and contributor record remains in `THIRD_PARTY.md`.
