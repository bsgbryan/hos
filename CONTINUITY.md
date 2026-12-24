# Back at the serial console

If nobody presses a key and no work is due, should an empty world wake the Pi fifty times a second? No. The optional simulation’s clock is not the kernel’s default schedule.

## Where to resume

**Implemented · HOS 0.33.0, source baseline `6bbb018`, 2026-12-22.** Check `git --no-optional-locks status -sb`, `git log -1` and the relevant diff before relying on this snapshot. The [normal image](README.md#status) echoes serial input. Simulation, adventure and a playable village desktop are opt-in. Pi 3 and Pi 4 have QEMU evidence; see the separate physical observation below. Check which image, board and storage the task concerns before building. Protect local save media.

- **One key:** follow [the interrupt and wakeup](ARCHITECTURE.md#the-knock-that-almost-got-lost). Core 0 owns the UART and scheduling; workers exchange bounded work. Local interrupt masking is not cross-core synchronization.
- **One tick:** [the adapter](src/ecs.rs) owns the HOS queue and wakeups. Legion owns typed storage, queries and deferred changes. Finish pending work first. The [manifest](Cargo.toml) and [lock](Cargo.lock) pin Legion core 0.1.0 at `58e3a396032e735eb9a30bcf1e20c832aaa27181` deliberately. [Why the extraction stopped there](PROVENANCE.md#legion-extraction-decision--phase-23).
- **One future world:** native application hosting is proposed for Phase 31, not a dependency update. Keep input, pacing and presentation on the host. A cheaper view cannot change history or disclose hidden facts. Board drivers, DMA, memory budgets and measured performance need independent evidence. Don’t turn a GPU intermediate format into a promise of hardware support.

## Physical Pi 3B+ boot

Bryan retained [permissive HOS licensing](LICENSING.md) in `290724d`. The [development disk workflow](README.md#pi-3b-development-sd-image) packages the unchanged echo path for local testing, not distribution. Verify the exact card and backup before flashing.

2026-12-24 · Bryan Maynard flashed the Pi 3B+ development image with Etcher and applied Micro-USB power. Ada (ChatGPT) captured one boot on Apple Silicon macOS via CP2102 at 921600 8N1, ground and Pi TX only. HOS 0.33.0, packaging `b9fc6a0`, local image SHA-256 `821b9e26ef2280527bb43717926106b749f9ad396b552ba48fc9ea36625095da` (no card readback). The kernel reported EL1, MMU/caches/stack verified, online mask `0xf`, initialization 55,244,115 ns and `HOS ready: UART echo` at 0.068227 s. Not power-on timing or a benchmark. Of 803 bytes, `ff ff` preceded the text and `ff 5b 0e 00` followed it; a separate five-second listen returned zero bytes. Cause unknown. Pi RX was disconnected for this capture.

`Memory: none | 0 free, 0 reserved` means [discovery fell back](src/memory.rs), not that the board lacks RAM. The on-card DTB input has a zero-length memory bank and an active `/reserved-memory/linux,cma` size of 64 MiB without `reg`. [The parser](src/memory/fdt.rs) rejects unplaced active reservations. Firmware can change both before handoff. Inspect the actual handoff and first rejection before changing policy; never guess free frames.

A second cold boot repeated the empty inventory and `0xf` (55,199,427 ns initialization, 803 bytes, same prefix but `9e 92 1e 00` suffix). With Pi RX connected, raw host probes verified a letter, a randomized message and CR → LF. No direct evidence yet of the wait instruction or individual interrupts.

[Physical echo workload](README.md#physical-echo-on-macos), macOS 27.3 Python 3.13.3: one 128-byte request returned only 64 bytes within one second. After reopening, 64 unsolicited bytes were observed, not identified. A subsequent probe and isolated 128/256-byte trials passed. A complete rerun measured 1-byte median 0.264 ms, p99 0.384 ms; 256-byte median 4.720 ms, p99 5.301 ms, 52.53 KiB/s. This is end-to-end, not kernel latency or proof of reliable continuous streaming. Keep timeouts visible and capture late bytes before closing.

Host control: with disposable copies of the pinned input, the HOS parser rejected the original, changing only `/memory@0/reg` to `0 0x3c000000`, and disabling only the CMA node. Applying both changes passed. These are synthetic inputs, not a safe memory map. [Handoff diagnostics](ARCHITECTURE.md#physical-diagnostics) now report the original validation path. QEMU 10.0.0 on Pi 3 and Pi 4 distinguished valid FDT, rejected legacy tags and an unplaced 64 MiB pool. Physical cause still unknown; capture `Handoff result:` before proposing a fix. A separate `uart_trial` kernel now measures one 128-byte exchange. QEMU checks split input and a single trailing U1 summary. No physical U1 run yet; do not infer the cause of the 64-byte timeout. Use [the handoff disk first](README.md#pi-3b-development-sd-image); keep the original echo disk for recovery. On Pi 3 release builds with rustc 1.100.0-nightly (c656540d6), `rust-size -A` reported `.text` / `.bss` bytes: normal 87,232 / 656,896, handoff 90,400 / 656,896, trial 92,848 / 657,024. All three raw images were 136,840 bytes. Alignment hides section growth; this does not measure live stack depth.

## Before moving the checkpoint

Follow [project rules](AGENTS.md) and [licensing review](LICENSING.md). For behavior, use the five required test categories and both board suites sequentially with exactly one board feature. For documentation, check links, inventory and `make test_licensing`. Verify the separate wiki and actual upstream tips before an authorized publication; a tracking branch can be stale.

Replace dated status when a milestone changes. Cite the revision, what ran, where it ran, remaining gaps and the next **proposed** decision. Prefer fresh evidence to a handoff; surface contradictions. Keep private notes and transcripts out of Git. This guide is not a contract or permission to ship.
