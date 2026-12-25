# Who wakes the computer up?

Imagine you’re halfway through a good book and expecting a friend. Do you get up every few seconds to open the front door?

Of course not. You wait for a knock.

Now for the awkward bit. **What if your friend knocks in the instant between your last look outside and you putting on your headphones?**

That tiny gap matters to an operating system. Let’s follow a single `a` through the default HOS image. We’ll use the serial terminal because we can see both ends of the trip without needing a display driver, a game or a filesystem.

[Try it](#try-it-in-qemu) · [The race](#the-knock-that-almost-got-lost) · [Writing to the terminal](#did-my-message-get-there) · [Submitting simulation work](#why-cant-a-worker-just-move-the-player)

## Try it in QEMU

With the [development tools](https://github.com/bsgbryan/hos/wiki/Native-development-tools) installed and the [pinned dependency cached](README.md#development-and-testing), run `make qemu BSP=rpi3` from HOS. This builds the default image and starts an interactive emulator. It can replace the local `kernel8.img`; keep any image you need first. Wait for `HOS ready: UART echo`, type `a` in the terminal, then press Enter. Expect an `a` and a newline. Stop this serial-stdio run with Ctrl-C in the launching terminal. Use `BSP=rpi4` separately for the other board.

Seeing a letter come back doesn’t prove the CPU slept. A busy loop could do that too. That’s why [the boot tests](tests/boot.py) look for more than the letter. Try `make test_boot BSP=rpi3` for a terminating check; `make test_unit` exercises the waiting logic with simulated interrupts. These tests are not physical-board measurements.

## Follow the letter

The UART is the hardware that receives and transmits serial bytes. Its interrupt request (IRQ) is the knock. The handler doesn’t have to understand a single game rule. It has a smaller job: keep the incoming bytes safe and tell the right task there’s work.

```mermaid
flowchart TD
  Key[Terminal sends a byte] --> Port[PL011 receive FIFO]
  Port --> IRQ[Receive or timeout interrupt]
  IRQ --> Queue[Copy a bounded batch into RAM]
  Queue --> Ready[Mark console ready]
  Ready --> Echo[Foreground echo task]
  Echo --> TX[Queue a copied write]
  TX --> IO[Foreground transmitter]
  IO --> Out[PL011 transmit FIFO]
  Out --> Term[Terminal receives the echo]
```

Notice what isn’t on the arrow from the interrupt to the task: the letter. **The queue holds the data. The ready bit holds the news.** Three arrivals can set the same bit without compressing `cat` into `c`. That distinction lets the scheduler work from a small snapshot rather than carrying every byte itself.

| Stop along the way | How much work? | What if it can’t finish? |
|---|---|---|
| [Receive handler](src/bsp/device_driver/uart_rx.rs) | At most 32 bytes per service, 256-byte receive queue on this [PL011](src/bsp/device_driver/bcm/bcm2xxx_pl011_uart.rs) | Keep older queued bytes and count newly dropped ones. A carriage return becomes a newline on removal. |
| [Echo](src/runtime/echo.rs) | Up to 16 characters per turn | If the write queue is full, keep that batch intact and wait for space. Don’t overtake it with newer input. |
| [Transmit service](src/io/service.rs) | Eight outstanding requests including echo; at most 16 bytes from one request per turn | Arm transmit readiness when blocked. A completed request can wake the waiting echo task. |

Try predicting what happens to a burst of 17 characters if all are waiting when echo starts. The first turn can take 16. The seventeenth remains queued. The task yields after a full batch, so it doesn’t need an eighteenth character to wake it up.

## The knock that almost got lost

Suppose we checked for work, found none, handled an interrupt and **then** went to sleep. The handler might already have marked a task ready. Who would wake us for it now?

Look at [`LocalIrq::wait_for`](src/interrupt.rs). It masks local IRQ handling around both the empty check and `WFI`, the Arm instruction for waiting for an interrupt. Masking delays the handler; it doesn’t make a pending interrupt disappear.

```mermaid
sequenceDiagram
  participant CPU as Core 0 foreground
  participant HW as Interrupt controller
  participant ISR as IRQ handler
  CPU->>CPU: Mask local IRQ handling
  CPU->>CPU: Take ready bits and find none
  HW-->>CPU: UART IRQ becomes pending
  CPU->>CPU: WFI can return with IRQ pending
  CPU->>CPU: Restore IRQ handling
  CPU->>ISR: Service pending IRQ
  ISR-->>CPU: Publish console ready bit
  CPU->>CPU: Check again and take work
```

A wakeup is a reason to look again, not evidence that a particular task is runnable. The loop also handles an empty wakeup. And the door analogy has a limit: masking **this** core’s IRQs does nothing to stop another core from touching shared memory. Workers need synchronized storage or a channel, plus notification when the boot core might be asleep.

The [scheduler](src/runtime/scheduler.rs) takes one ready snapshot per round. Each bit earns one turn. `Yield` republishes a bit for another round; `Wait` relies on a future notification; `SleepUntil` requests an alarm. A budget overrun is counted, not forcibly preempted. A callback that never returns still holds everyone up.

## Did my message get there?

The word *accepted* hides two questions. Did HOS take responsibility for the bytes? And did the UART take them from HOS? Neither tells us whether a person has read them.

### Kernel API: asynchronous writes

After startup, any core can call [`io::write(bytes, deadline, callback)`](src/io/service.rs). This is an internal Rust interface, not a userspace ABI. [Result types and limits](src/io.rs) · [real caller](src/runtime/io_test.rs).

| Observation | What you own or can do next |
|---|---|
| `Ok(id)` | HOS copied 1–64 bytes. Reuse your buffer. Expect one foreground callback on core 0. `None` means no deadline; `Some` is an absolute physical-counter value, not milliseconds. |
| `Err(Full)` | Nothing was queued. No callback. Yield and retry later; don’t spin. |
| `Length`, `Deadline`, `IdExhausted` | No callback. Fix the length or deadline; a spent ID space won’t recover this boot. |
| `cancel(id)` returns true | Future transmission was stopped. Still wait for the report. A stale or already stopped request returns false. |
| `Report` | Inspect `status` and `bytes`. `Accepted` means the hardware FIFO took the whole message. `Cancelled`, `TimedOut` and `TimerUnavailable` can leave an accepted prefix. `ticks` excludes callback delay. |

A four-byte write of `HOS!` times out with `bytes = 2`. Retrying the entire message could produce `HOHOS!`. If the caller still wants the rest, the unsent suffix starts at **`S`**. That’s a good reason to keep the byte count even on failure. Boot and panic diagnostics take a separate synchronous path and may interleave with ordinary output.

See the [UART design notes](https://github.com/bsgbryan/hos/wiki/Asynchronous-UART-writes) and try `make test_io BSP=rpi3` for backpressure and timeout scenarios.

## Physical diagnostics

The Mac received 64 bytes of a 128-byte echo before its deadline. Did the Pi receive all 128? The [physical evidence](CONTINUITY.md#physical-pi-3b-boot) cannot answer that. Another puzzle comes first: how did a kernel with working stacks find zero allocatable frames?

**Opt-in builds:** `handoff` reports the firmware map, `frame_trial` checks one lease, `frame_stress` extends that check to allocator exhaustion, and `uart_trial` measures a single exchange. None belongs in the default kernel. Use isolated build directories, distinct image names, manifest modes and banners, never an in-place firmware edit. Reject conflicting image features. No heap, disk writes, periodic tick, arbitrary address reads or new Legion dependency.

### First checkpoint: where did memory discovery stop?

`make test_handoff BSP=rpi3` (or `rpi4`) checks a valid flattened device tree (FDT), invalid legacy tags (ATAG), and a synthetic size-only pool. `Handoff result:` identifies the last check reached on rejection, not a dump of every error. `cursor` is the byte position of the latest token, reservation or tag (zero before parsing); property finalization happens on the next boundary. `declared=0` means no usable length field or a zero declaration. A recorded range may itself be invalid. Only the normal `Memory:` totals describe published frames.

1. In [kernel initialization](src/main.rs), core 0 still owns the firmware pointer in `x0` via the `firmware` argument. Capture facts during [discovery](src/memory.rs), **before** translation changes. Retain only copied integers and reason codes; never revisit an old pointer to print a diagnostic. Use the existing trusted-pointer contract; an aligned address alone does not prove readability.
2. Carry the first failure out of [record validation and frame selection](src/memory/physical.rs) and the [device-tree parser](src/memory/fdt.rs). Distinguish null, misalignment, overlap, bounds, unsupported format, header, token/property, range, unplaced active reservation, missing RAM and reservation overlapping the image. Include a byte offset or range index where known. Keep legacy tag failures distinct. Do not add a more permissive second parser.
3. Budget 512 bytes for the boot-core trace (not total stack depth) including at most eight observed ranges in wire order (kind, physical base and length in bytes). Count omitted ranges; reaching the reporting limit never stops validation. An unplaced request has no base, not base zero. Never print untrusted strings or raw memory. On rejection discard **all** candidate frames as today. An early failure says nothing about later nodes.
4. After driver setup, before runtime dispatch, emit at most 15 timestamped lines via the [boot writer](src/print.rs): pointer, record kind, declared length if known, bounded ranges, omitted count and first failure or accepted totals. Leave the existing `Memory:` line and echo contract intact. No output before UART initialization is guaranteed. A capture starting late requires a new cold boot.

For example, an enabled pool with `size` but no `reg` must still reject, while a disabled size-only pool need not reserve a range. A zero-byte RAM bank is a separate error. The file on the card is not the firmware handoff. Change one cause per fixture; never disable a live reservation or substitute a guessed bank to obtain a green test.

#### Looking beyond an unplaced request

Only on `unplaced-reservation`, replay the same bounded FDT walk once before translation. Replace the range callback with a discard sink, reset the observed range count and count active unplaced nodes instead of stopping at them. No other parser checks are bypassed. The original rejection and cursor survive even if the replay succeeds. `Survey: complete` means end of tree with RAM under these checks, **not** inventory validation or a guarantee that all bindings are valid. Otherwise the survey gives the later check and cursor; observations including reference counts can be incomplete.

- `Pool:` compares the first active unplaced child’s entire name and entire `compatible` value to `linux,cma` and the single string `shared-dma-pool`. False includes absent or different values. Boolean flags report presence. `malformed` flags missing/invalid size, invalid optional numeric shapes, duplicate tracked keys, conflicting handles, nonempty booleans or simultaneous no-map and reusable. It is not a schema validator.
- `Placement:` prints optional alignment and the first allocation window (base, length) in hexadecimal bytes without a prefix; `windows` counts whole tuples. Never use a partial list for placement.
- `Bindings:` prints the decimal handle (`phandle` or legacy `linux,phandle`), matching standard `phandle` fields and matching 32-bit `memory-region` cells anywhere, including disabled nodes. `bad-cells` flags empty, misaligned-length or invalid-handle reference lists. No handle means no matches are possible. Even a complete scan with one owner and zero matches cannot rule out implicit default-pool users or other bindings.

Host regression budget: 32 rejected trees with 4,096 RAM tuples and 4,096 late reference cells each in under two seconds, including replay. This bounds a test workload, not boot latency on hardware.

#### D5.3: set the pool aside before lending a frame

If a driver asks for its buffers back, can HOS move a frame while a caller holds its physical address? [A frame lease](src/memory.rs) gives us no way to do that. [DTSpec v0.4, §3.5](https://github.com/devicetree-org/devicetree-specification/blob/v0.4/source/chapter3-devicenodes.rst#reserved-memory-node) separates the dynamic reservation (`size`) from Linux’s choice of default allocator (`linux,cma-default`). `reusable` permits borrowing **with reclamation**, not unrestricted lending. Zero explicit references do not cancel the request. The [pinned Pi overlay](https://github.com/raspberrypi/linux/blob/303cc1dea26799eb7e81fc76d40779d8239eb01f/arch/arm/boot/dts/overlays/cma-overlay.dts) changes size; `cma-default` suppresses that override, not the base request. A zero size is not a disabled node.

**Opt-in `frame_trial` experiment only.** Bryan Maynard approved bounded placement and the leased-frame check. The ordinary and handoff builds still reject active unplaced requests. The trial requires FDT and exactly one enabled size-only `linux,cma` child with `compatible = "shared-dma-pool"`, `reusable`, `linux,cma-default` and one valid standard `phandle` (no legacy alias). Require the observed 64 MiB request in the parent’s cell width, exact compatible string, valid empty flags, and no unsupported properties or constraints. Never match by node name alone. Keep `reg` precedence, disabled-node rules and fixed exclusions. Reject malformed, duplicate or ambiguous metadata, explicit pool consumers, `no-map`, explicit alignment or allocation windows and additional active dynamic requests. Recheck the entire stable tree with a discard sink: count matching standard and legacy handles and reject any matching `memory-region` cell, even on a disabled node. This is a narrow binding check, not detection of every possible implicit user. Never authorize allocation from the diagnostic trace.

After complete validation, subtract the kernel prefix, firmware blob, initrd and all fixed exclusions from full in-bounds frames. Scan the existing [bitmap](src/memory/physical.rs) high to low once (at most 65,536 frames); take the highest contiguous 1,024-frame run aligned to 64 KiB. A hole resets the run. No fit or later error means empty inventory, never partial publication. Record the interval, exclude it from general allocation and normal translation for the boot. No device programming, pool borrowing, Linux CMA implementation or promise of DMA reachability. Revisit before enabling any consumer.

**Prediction, not a hardware result.** For the [captured bank](CONTINUITY.md#physical-replay--8d4089f-2026-12-24) and the `8d4089f` Pi 3 handoff ELF (`__kernel_end = 0x1c0000`), 15,168 frames minus 28 low frames (including the first 4 KiB reservation), one FDT frame and 1,024 pool frames leaves 14,115 free and 1,053 reserved. Candidate interval `[0x37400000, 0x3b400000)`. Recompute from each image and handoff; never hard-code these addresses. A fixed hole inside that interval must move the run or fail, not disappear from accounting.

Before publication, reconcile the original RAM bitmap population against reserved plus allocatable frames and check that no pool bit survived. After installing the MMU, the [boot-core probe](src/memory.rs) checks read and write translations for every frame covering the firmware tree and pool (unmapped), then for one exclusively leased frame (identity-mapped writable RAM). It writes distinct volatile 64-bit patterns at offsets 0 and 65,528, reads both back, drops the lease and checks that the allocator returns the same address and restores counts. No accesses through the old lease after release. This tests CPU-visible memory, not cache eviction, DMA coherence or every RAM cell. A rejected map or exact fit with no free frame skips the writes; a failed invariant stops the kernel.

`make test_frame_trial BSP=rpi3` or `BSP=rpi4` checks the synthetic placement, exact accounting, consumer rejection, fragmented map, legacy tags, and subsequent echo. Host checks include both node orders, a straddling blob, late initrd, exact fit, depletion and recovery. Budget: 64 failed full 4 GiB window scans under two seconds on the development host and raw trial kernel at most 65,536 bytes over the 136,840-byte reference. No timing claim about physical RAM.

#### What survives when every other lease is dropped?

`frame_stress` includes the one-frame trial. Only after that succeeds, core 0 holds all available leases in private static slots (16,384 × 16 bytes plus the boot lock). The allocator cannot supply its own test storage. Outside 2–16,384 free frames skip this extra pass, never test a smaller prefix. A rejected map never enters it. This is bounded boot work before dispatch, not an interrupt handler or scheduled workload.

Require ascending distinct frame addresses, then one failed allocation. Check live writable translations and write address-dependent complementary words at offsets 0 and 65,528. Read them back, release even-numbered **leases** starting with index zero, and remember their addresses only. Refill those holes in order with inverted patterns. Require another failed allocation, read both populations in reverse order and drop every lease. Verify exact counts at each transition. Two failures are intentional; a mismatch stops boot. The `ns` field measures this pass with the guest counter, excluding the initial trial and progress lines. No cache maintenance, DMA, full-byte coverage or concurrent allocation is implied.

Host budget: eight cycles at each of 2, 3, 63, 64, 65, 14,116 and 16,384 leases in under two seconds. Keep the existing raw trial size ceiling and ten-second QEMU boot deadline. Compare `make test_frame_stress` with `make test_frame_trial` on the same board; the larger static footprint can change the free count.

### Second checkpoint: which side stopped moving?

Every byte value is legal echo data. A magic query character would corrupt the measurement. Prefer a separate, explicitly identified lab session over inserting unsolicited log lines into the normal stream. One fixed 128-byte trial per boot, with baseline and final snapshots. Core 0 clears stale RX and sets the baseline immediately before the banner. Send nothing until `HOS trial: U1 ready 128` ends in LF. Early or excess input can contaminate the trial. The host sends one payload, expects exactly 128 transformed bytes (CR becomes LF), then reads a separate bounded summary. No in-band command parsing. Do not run `test_hardware` against this mode.

| Observation | Owner and interpretation |
| --- | --- |
| UART IRQ entries, receive/timeout and transmit flags | Core 0 counts the existing masked-status sample, not a second register read. Multiple flags can share one entry. |
| Received bytes, framing/parity/break/overrun flags, queue drops | Count on the original PL011 data-register read before narrowing. Reuse the [queue](src/bsp/device_driver/uart_rx.rs) drop count. Overrun is evidence of loss, not an exact byte count. |
| Empty waits and returns, console and I/O turns | Count only core 0 scheduler waits around [WFI](src/interrupt.rs), not worker waits. A return need not mean UART activity or time spent asleep. Reuse [task statistics](src/runtime/scheduler.rs). |
| Accepted bytes, full observations, pending writes and subsequent progress | Reuse [I/O statistics](src/io.rs). Count recovery once on the first accepted byte after a stall episode. FIFO acceptance does not prove wire delivery. |

The [U1 summary](src/runtime/trial.rs) follows the 128 echo bytes without a separator: ASCII `U1`, 18 fields each preceded by one space (eight lowercase hexadecimal digits, saturating at `ffffffff`), then LF. Exactly 165 bytes in three submissions (64, 64, 37). Fields in order: UART entries, RX flag, RX timeout flag, TX flag, DR reads, framing, parity, break, overrun, queue drops, scheduler waits, returns, console turns, I/O turns, FIFO bytes accepted, stalls, outstanding writes and recoveries. Flag counts can overlap. No further echo or trial until reboot. Wait and return counts include the preceding idle interval. Host deadline of one second starts at payload submission, not at board power-up.

Use saturating counters and bounded core-0 snapshots with local interrupts masked, no nested queue locks. Never format or transmit from an interrupt. Freeze the final snapshot after the last echo byte reaches the FIFO, before summary submission. Send at most four 64-byte summary writes via [the existing dispatcher](src/io/service.rs), one per turn, retaining rejected work until space is signalled. No second writer. If input is lost or TX stops, the report may never arrive: the host fails after one second and records partial counts, not a fabricated diagnosis. A fresh boot resets the trial. A watchdog or independent observation channel is a separate experiment; a timer could wake the very stall we seek.

### Evidence required before a card change

- Host: verify valid and malformed records, late rejection after valid ranges, overflow, saturation, simultaneous IRQ flags, a full queue and recovery. Compare allocation and echo outcomes with instrumentation absent. Require exact conflict diagnostics.
- Emulation: extend [boot checks](tests/boot.py) for positive and fallback records, byte order, partial requests, no unsolicited output and stalled writes. Run both board suites sequentially. QEMU cannot validate Pi firmware or reproduce USB buffering.
- Cost: compare fresh normal and opt-in binaries and linked sections with the same toolchain. Check normal output for absent diagnostic records and symbols. Report scratch, stack and image deltas separately: the [linker](src/bsp/raspberrypi/kernel.ld) aligns sections to 64 KiB. Reference only: the packaged 0.33.0 Pi 3 echo kernel was 136,840 bytes (SHA-256 `a911341ba8be3560d73138d82b14e61bd41a73cb477e86718c28e10afb0d3cd3`).
- Physical: keep a known-good echo card or recoverable image. Get explicit media confirmation. Compare cold boots and identical payloads with and without measurement. Report missing summaries and timeouts alongside successes, never infer the culprit from a 64-byte boundary alone.

## Why can’t a worker just move the player?

What if core 0 is halfway through finding everything that can move? Removing an entity at that instant could change the very rows it’s walking. HOS passes a request, not a mutable world reference. The pinned [Legion core](https://github.com/bsgbryan/legion/tree/58e3a396032e735eb9a30bcf1e20c832aaa27181) owns the traversal; HOS decides when it gets another turn.

```mermaid
flowchart TD
  Submit[Submit a request after startup] --> Space{Room in the FIFO?}
  Space -->|No| Return[Return request without callback]
  Space -->|Yes| Queue[Queue and notify core 0]
  Queue --> Choose{Active tick?}
  Choose -->|Yes| Batch[Resume one batch]
  Choose -->|No| Next[Take oldest waiting request]
  Next -->|Tick| Batch
  Next -->|Apply| Edit[One structural command]
  Batch -->|Pending| Yield[Keep active request and yield]
  Yield --> Choose
  Batch -->|Ready| Report[Complete outside queue lock]
  Edit --> Report
```

### Kernel API: the ECS dispatcher

[`ecs::submit(Request { tag, op, complete })`](src/ecs/runner.rs) accepts `Op::Tick` or `Op::Apply(command)` after multicore startup. The FIFO has **16 waiting slots**, excluding an active tick. `Err(request)` gives the work back; `Ok(())` promises one bounded callback on core 0, not successful gameplay. The callback may submit more work. Correlate by `tag`, not by which worker ran first.

`Report.result` is `Ok(None)` for a successful tick, `Ok(Some(entity))` for a successful command, or the error. The ID reported after destruction is already stale. The runner continues after individual failures and reports the first; earlier effects aren’t undone. `stats` is cumulative. This FIFO is separate from Legion’s 16 deferred command slots **inside** a tick.

**Try a little detective work.** Why does `make test_ecs BSP=rpi3` expect exactly 2,396 runner turns? [The scenario](src/runtime/ecs_test.rs) moves 24 rows, then checks all 24, eight candidates per turn. That’s three turns per system. There are 15 initial ticks plus 128 from each of three workers. One extra batch handles the first tick’s deferred replacement. One standalone request deliberately targets the old identity.

| Quantity | Derivation | Expected |
|---|---|---:|
| Ticks | 15 + 3 × 128 | 399 |
| Matches | 399 × 2 × 24 | 19,152 |
| Runner turns | 399 × 2 × 3 + 1 + 1 | 2,396 |

Those are counts from the test contract, **not** elapsed time or a claim about every HOS application. A mismatch tells you where to start looking. Correct matches but extra turns? Look at batching and deferred commands before blaming the clock.

[Back to the village](README.md#play-the-village-desktop) · [Boot checks](https://github.com/bsgbryan/hos/wiki/Boot-validation) · [Source history and credits](THIRD_PARTY.md). The PL011 and console paths retain the project’s credits to Andre Richter and the Rust Raspberry Pi OS Tutorials.
