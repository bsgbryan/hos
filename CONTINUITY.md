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

`Memory: none | 0 free, 0 reserved` means [discovery fell back](src/memory.rs), not that the board lacks RAM. The on-card DTB input has a zero-length memory bank and an active `/reserved-memory/linux,cma` size of 64 MiB without `reg`. [The parser](src/memory/fdt.rs) rejects unplaced active reservations. Firmware can change both before handoff. Never guess free frames.

A second cold boot repeated the empty inventory and `0xf` (55,199,427 ns initialization, 803 bytes, same prefix but `9e 92 1e 00` suffix). With Pi RX connected, raw host probes verified a letter, a randomized message and CR → LF. No direct evidence yet of the wait instruction or individual interrupts.

[Physical echo workload](README.md#physical-echo-on-macos), macOS 27.3 Python 3.13.3: one 128-byte request returned only 64 bytes within one second. After reopening, 64 unsolicited bytes were observed, not identified. A subsequent probe and isolated 128/256-byte trials passed. A complete rerun measured 1-byte median 0.264 ms, p99 0.384 ms; 256-byte median 4.720 ms, p99 5.301 ms, 52.53 KiB/s. This is end-to-end, not kernel latency or proof of reliable continuous streaming. Keep timeouts visible and capture late bytes before closing.

Host control: with disposable copies of the pinned input, the HOS parser rejected the original, changing only `/memory@0/reg` to `0 0x3c000000`, and disabling only the CMA node. Applying both changes passed. These are synthetic inputs, not a safe memory map. [Handoff diagnostics](ARCHITECTURE.md#physical-diagnostics) now report the original validation path. QEMU 10.0.0 on Pi 3 and Pi 4 distinguished valid FDT, rejected legacy tags and an unplaced 64 MiB pool.

A separate `uart_trial` kernel now measures one 128-byte exchange. QEMU checks split input and a single trailing U1 summary. No physical U1 run yet; do not infer the cause of the 64-byte timeout. Keep the original echo disk for recovery. On Pi 3 release builds with rustc 1.100.0-nightly (c656540d6), `rust-size -A` reported `.text` / `.bss` bytes: normal 87,232 / 656,896, handoff 90,400 / 656,896, trial 92,848 / 657,024. All three raw images were 136,840 bytes. Alignment hides section growth; this does not measure live stack depth.

### Physical handoff · 2026-12-24

Bryan powered the Pi 3B+; Ada (ChatGPT) captured 1,046 bytes receive-only via CP2102 at 921600 8N1. [Handoff build](README.md#pi-3b-development-sd-image) from `9f6814c`, local disk SHA-256 `85eb4f70caf103e1dd35af5544f3d7f3b2ca19058f482d4623a2101b7aa67df2` (no card readback). HOS 0.33.0 reported all four cores online, initialization 56,386,979 ns and readiness at 0.072007 s. No leading noise; trailing `ff ff 0f 00` remains unexplained.

```text
Handoff: x0=0x2eff7200 kind=FDT declared=36300 bytes
Observed reserved base=0x0 bytes=0x1000
Unplaced request bytes=0x4000000
Handoff result: unplaced-reservation cursor=2504 omitted=0
Memory: none | 0 free, 0 reserved (64 KiB frames) | guard verified
```

The first rejection is an enabled reservation without a fixed range. Its 64 MiB size matches the packaged CMA request, but the report does not identify the live node. Cursor 2504 is the parser boundary, not a physical address. Zero omissions means the trace did not fill **before rejection**, not that later RAM or reservations were inspected. Next: identify the request and inspect remaining banks without publishing a partial map. No allocation policy change.

### Diagnostic replay · after `cabc69b`, 2026-12-24

The [handoff replay](ARCHITECTURE.md#looking-beyond-an-unplaced-request) now follows an unplaced request without offering later ranges to the allocator. On the Mac the pinned **unmodified file**, not live firmware, produced `unplaced-reservation` at 1700 (exact `linux,cma`, single `shared-dma-pool`, handle 64), then `range` at 25108 on zero-length RAM. Zero matching cells **so far** is inconclusive. Host trace size 392 bytes. Pi 3 handoff release with rustc nightly `c656540d6`: `.text` 98,432, `.bss` 665,216, raw 136,840 bytes; not a stack measurement.

`make test` passed sequentially for `BSP=rpi3` and `BSP=rpi4` under QEMU 10.0.0, including malformed input, bounded stress, synthetic pool, empty inventory and echo. `make test_sd_diagnostics BSP=rpi3` checked both disks and booted extracted kernels, not VideoCore firmware. New local `hos-rpi3-handoff.img` SHA-256 `6f0ca43a13430815d98a84cc87bee0a7324a64de09d6311568be2eb3b5d290b0`.

### Physical replay · `8d4089f`, 2026-12-24

One receive-only Pi 3B+ cold boot of the diagnostic image above: 1,439 bytes, no leading noise, trailing `ff 6f 1e 00` unexplained. Kernel initialization 62.871718 ms, core mask `0xf`, echo readiness banner at 82.825 ms. No input sent. Selected records without timestamps:

```text
Handoff: x0=0x2eff7200 kind=FDT declared=36300 bytes
Observed reserved base=0x0 bytes=0x1000
Observed RAM base=0x0 bytes=0x3b400000
Unplaced request bytes=0x4000000
Pool: linux,cma=true shared-dma-pool=true no-map=false reusable=true linux,cma-default=true malformed=false
Placement: alignment=None windows=0 first=None
Bindings: handle=Some(64) phandle-fields=1 memory-region-matches=0 bad-cells=false
Survey: complete cursor=32416 unplaced=1
Handoff result: unplaced-reservation cursor=2504 omitted=0
Memory: none | 0 free, 0 reserved (64 KiB frames) | guard verified
```

Unlike the packaged zero-length placeholder, the live bank spans 948 MiB (15,168 frame-sized units **before** exclusions). The first 4 KiB is explicitly reserved. Do not infer usable frames from this survey: it does not perform image, blob or final inventory checks. The single unplaced request matches `/reserved-memory/linux,cma`. No explicit `memory-region` match does not rule out implicit consumers. Bryan approved [bounded placement in a separate trial](ARCHITECTURE.md#d53-set-the-pool-aside-before-lending-a-frame), not a change to the default kernel.

### D5.3 · after `0e44075`, 2026-12-24

`make test` passed sequentially for Pi 3 and Pi 4 on macOS with rustc nightly `c656540d6` and QEMU 10.0.0. Both emulated boards verified pool exclusion and one leased frame through release and reuse; both rejected an early consumer, fragmentation and legacy tags without trial writes. Host tests reproduced 14,115 free / 1,053 reserved for the prior diagnostic geometry; a temporary copy of the packaged tree with just RAM populated also matched. Neither is a live frame test.

Pi 3 `frame_trial` release: 145,136 raw bytes versus 136,840 ordinary; `.text` 101,940 versus 87,232. `rust-nm` shows `__kernel_end` at `0x1b0000`, one frame earlier than the prior handoff ELF. If the board repeats the bank, fixed exclusions and one-frame blob, predict 14,116 free / 1,052 reserved, pool `[0x37400000, 0x3b400000)`, first lease `0x1b0000`. The offline `sd_frame_trial` bundle for `4e3085c` matched that kernel byte-for-byte (SHA-256 `290209acc26a1000ad9304a52b4e11e025d2c5c8ebb111f032a173cf8a32d558`); disk SHA-256 `0aa6fdbe85c5905db77de4a2bfc59a46d5dd972b5466c7b30f6a019de91e4662`. `make test_sd_boot` and `make test_sd_diagnostics` verified and emulated the extracted Pi 3 kernels. The trial runs automatically; do not send a command.

### Physical frame trial · `f235b24`, 2026-12-24

One Pi 3B+ cold boot with the trial disk above, receive-only at 921600 baud. Captured 988 bytes, no leading noise, unexplained trailing `b2 fe 00`. All four cores online (`0xf`), kernel initialization 78.908282 ms. Selected records:

```text
[    0.086013] Memory: FDT | 14116 free, 1052 reserved (64 KiB frames) | guard verified
[    0.091463] Frame trial: pool=0x37400000..0x3b400000 kernel-end=0x1b0000 fdt=0x2eff7200
[    0.092503] Frame trial: verified frame=0x1b0000 pool-unmapped write read release reuse
[    0.093439] HOS ready: UART echo
```

The prediction matched: 27 low frames + one tree frame + 1,024 pool frames = 1,052 reserved; 14,116 free (882.25 MiB). The [probe](src/memory.rs) checked pool and tree translations, read back distinct words at both ends of one leased frame, released it, reacquired the same address and restored counts. This is CPU-visible evidence, not a full RAM test, cache flush, DMA transfer or bidirectional echo test. Only `frame_trial` places the request. Two further receive-only boots on the same setup matched the counts, pool interval, kernel end, FDT pointer, verified frame, online mask and readiness banner. Each capture had 988 bytes. No serial input was sent; power transitions were operator-cued, not electrically measured.

| Boot | Kernel init (ms) | Verified timestamp (ms) | Ready timestamp (ms) | Trailing bytes (hex) |
| --- | ---: | ---: | ---: | --- |
| 1 | 78.908282 | 92.503 | 93.439 | b2 fe 00 |
| 2 | 78.840937 | 92.434 | 93.370 | fb 00 00 |
| 3 | 78.756562 | 92.355 | 93.291 | 96 f8 00 |

The timestamps are kernel-relative, not electrical power-on times. Three matching trials do not establish long-term reliability or explain the tails. The stress experiment below is separate; ordinary boot still rejects the unplaced pool.

### Exhaustion and refill · after `13772e7`, 2026-12-24

`frame_stress` extends the [one-frame test](ARCHITECTURE.md#what-survives-when-every-other-lease-is-dropped). On macOS, nightly `c656540d6`, QEMU 10.0.0, sequential `make test` restored 14,301 frames on Pi 3 (81,531,008 guest ns) and 14,302 on Pi 4 (83,813,008 guest ns) with synthetic trees. Both rejected a consumer without writes. Single emulated observations, not board timings. `make test_sd_boot` and `make test_sd_diagnostics` passed for the extracted Pi 3 kernels.

The initial Pi 3 raw kernel exceeded the 202,376-byte budget at 210,672 bytes. Stress-only `-C opt-level=s` brought it to 145,132; 262,152 bytes of slots and boot lock are in BSS. Matching the SD build’s `--no-default-features` also eliminated a 45-byte difference. Tested kernel SHA-256 `dd647ab3b95879ea7633cd2035cb73ade620721663df232a57951258226ee6ab`, `hos-rpi3-frame_stress.img` SHA-256 `2dd03e8d1e2f512ef26e92f6f06d0816024196f6089c75522ba0fbd84394b752`. With `__kernel_end = 0x200000` and the previous map, predict 14,111 free, 1,057 reserved, 7,056 refilled, two intentional failures and all 14,111 restored. The stress image automatically writes endpoint patterns to every leased frame.

### Physical frame stress · `5db2bcd`, 2026-12-24

One Pi 3B+ cold boot of the stress disk above. Receive-only UART at 921600 baud: 1,129 bytes, no leading noise, unexplained trailing `fe fa 06 00`. Kernel initialization 90.615156 ms, online mask `0xf`. Selected records:

```text
[    0.100140] Memory: FDT | 14111 free, 1057 reserved (64 KiB frames) | guard verified
[    0.105590] Frame trial: pool=0x37400000..0x3b400000 kernel-end=0x200000 fdt=0x2eff7200
[    0.106631] Frame trial: verified frame=0x200000 pool-unmapped write read release reuse
[    0.107560] Frame stress: begin frames=14111
[    0.124973] Frame stress: restored=14111 refilled=7056 peak=14111 failures=2 ns=16893020
[    0.125804] HOS ready: UART echo
```

All predicted counts matched. The [stress pass](ARCHITECTURE.md#what-survives-when-every-other-lease-is-dropped) kept 7,055 leases live while refilling 7,056 holes at the expected addresses. Both attempts to allocate past capacity failed as required. Endpoint checks passed and all 14,111 frames (881.9375 MiB) returned to the free set. The 16.893020 ms counter interval includes translation checks, allocation, endpoint accesses and release, not the first trial or serial progress lines. One observation, not a bandwidth benchmark, full RAM sweep, DMA or concurrency test. Next proposed check: repeat this disk before changing the workload or ordinary boot policy.

## Before moving the checkpoint

Follow [project rules](AGENTS.md) and [licensing review](LICENSING.md). For behavior, use the five required test categories and both board suites sequentially with exactly one board feature. For documentation, check links, inventory and `make test_licensing`. Verify the separate wiki and actual upstream tips before an authorized publication; a tracking branch can be stale.

Replace dated status when a milestone changes. Cite the revision, what ran, where it ran, remaining gaps and the next **proposed** decision. Prefer fresh evidence to a handoff; surface contradictions. Keep private notes and transcripts out of Git. This guide is not a contract or permission to ship.
