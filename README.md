# Welcome!

Hello there and welcome to HOS, thank you for stopping by!

Head over to the [Wiki](https://github.com/bsgbryan/hos/wiki) for info and/or if you're interested in contributing!

# Status

HOS runs a cooperative, tickless scheduler on core 0 and three independently sleeping workers on cores 1–3. The Pi 3 and 4 images have been tested in QEMU, not yet on physical boards. `make qemu` starts native QEMU (Pi 3 by default; add `BSP=rpi4` for Pi 4).

## Multicore execution

Core 0 alone clears BSS and constructs the page tables. Before enabling the null guard it releases secondary cores via the Raspberry Pi firmware spin table (`0xe0`, `0xe8`, `0xf0`), followed by `DSB` and `SEV`. This requires the Pi 3/4 single-cluster, coherent EL2 spin-table boot environment, not PSCI. Each worker enters EL1 on its own 64 KiB stack, installs vectors and enables translation and caches using the same immutable tables. The linker reserves a 64 KiB guard below each stack, for 384 KiB total address space after BSS, without adding stack bytes to the image.

Workers wait for the boot core's distributor setup before enabling local IRQs. Each checks its live SP, stack translations and guard faults before publishing its bit in `smp::online_mask()`. Core 0 waits up to half a second for `0xf`, then continues with whichever cores are online. A late worker can still join. Core 0 remains the sole owner of the UART and alarm scheduler; worker attempts to schedule alarms return `TimerError::WrongCore`. Reading the architectural counter is supported on every core.

```rust
// One bounded turn per invocation. Returning Some yields behind queued peers.
fn process_chunk(core: usize, remaining: usize) -> Option<usize> {
  process_one_chunk(core, remaining);
  remaining.checked_sub(1)
}

smp::submit(2, process_chunk, 7)?; // eight turns pinned to core 2
```

`submit` accepts a function pointer and a word of state; it returns `InvalidCore`, `Offline` or `Full` instead of silently dropping work. Each worker has a FIFO for 16 jobs including its current turn. Callbacks run with IRQs enabled and without a queue lock. They must return promptly; there is no preemption, migration or work stealing. Use atomics or synchronized storage to publish results. Do not use the boot console from a worker.

Only an idle-to-runnable transition sends a targeted interrupt: local mailbox 0 on Pi 3, GICv2 SGI 1 on Pi 4. A worker masks IRQs across its final queue check and `WFI`; the queue lock is released before sleeping. A pending IPI wakes it even in this window. There is no periodic tick or broadcast on the work path. Shared frame allocation and each queue use separate acquire/release spinlocks. Keep critical sections short and never block while holding one.

## Inter-core communication

Use `channel::Spsc<T, N>` for one producer and one consumer, or `channel::Mpsc<T, N>` when several cores send to one consumer. Both are inline FIFOs with `N` usable slots (`N > 0`), suitable for `static` storage. Messages move by value. For a large buffer, send its `memory::Frame` lease rather than copying its contents. The sender must stop using the frame address once ownership transfers.

| Channel | Send | Receive | Synchronization |
| --- | --- | --- | --- |
| `Spsc` | `queue.producer()` leases one sender | `queue.receiver()` leases one receiver | Lock-free slot transfers, acquire/release atomics |
| `Mpsc` | Share `&queue` among producers | `queue.receiver()` leases one receiver | Per-queue spinlock with local IRQs masked; no waiting for free space |

`producer()` and `receiver()` return `None` when that endpoint is already leased. Dropping a lease permits reacquisition without flushing messages. Forgetting it permanently reserves the endpoint. `try_send(value)` returns `Err(value)` unchanged on overflow; `try_recv()` returns `None` on empty. There is no disconnection signal. Only `Send` payloads may cross cores. The generic channels carry data, not wakeups: schedule the consumer separately or use a completion for automatic delivery to core 0.

```rust
use crate::{channel::Spsc, memory::Frame};

static FRAMES: Spsc<Frame, 4> = Spsc::new();

fn hand_off(frame: Frame) -> Result<(), Frame> {
  let Some(mut tx) = FRAMES.producer() else { return Err(frame) };
  tx.try_send(frame)
}

fn take_frame() -> Option<Frame> {
  FRAMES.receiver()?.try_recv()
}
```

**Worker completions.** `channel::post` queues `Completion::Value(fn(usize), usize)` or `Completion::Frame(fn(Frame), Frame)` for the boot-core scheduler. On failure it returns the complete message. For example, a worker can retry a result on its next cooperative turn rather than busy-waiting:

```rust
use crate::channel::{Completion, post};

fn report_on_boot(value: usize) {
  crate::info!("Worker result: {}", value);
}

fn return_result(_core: usize, value: usize) -> Option<usize> {
  post(Completion::Value(report_on_boot, value)).err().map(|_| value)
}
```

The 16-slot completion queue publishes the ready bit on an empty-to-nonempty transition. A remote producer sends a core-0 mailbox interrupt (Pi 3) or SGI (Pi 4) only when the bit was not already pending. Local posts need no interrupt. The IRQ acknowledges the doorbell; it never invokes a user callback. Core 0 runs up to eight callbacks per turn with IRQs enabled and no queue lock held, then yields if more remain. Keep callbacks bounded. A delayed notification may cause an empty turn, not duplicate delivery.

`queue.stats()` and `channel::completion_stats()` expose capacity, current and peak occupancy, successful sends and receives, full-queue rejections and contended send attempts. Counts saturate; measure throughput by comparing snapshots over a counter interval. SPSC fields are sampled independently during traffic and contention is always zero. MPSC snapshots are consistent under the lock. Ordering across different producers follows successful enqueue order, not submission time.

## Memory management

HOS preserves the firmware handoff in `x0` and reads it before enabling translation. The first 64 KiB page is then unmapped as a null and downward stack guard. The boot stack spans `0x10000..0x80000` (448 KiB); code starts at `0x80000`. EL1 checks both read and write translation faults at the guard, as well as live stack, code, BSS and device mappings. A guard cannot catch a stack pointer that skips over it or guarantee a usable exception stack after overflow.

**RAM discovery.** The 4 GiB address window is not a RAM-size estimate. HOS accepts complete 64 KiB pages in reported ARM RAM below the BSP peripheral base (`0x3f000000` on Pi 3, `0xfe000000` on Pi 4). It rounds reservations outward, counts overlapping pages once, and excludes everything through the page-aligned kernel end, including BSS and translation tables. Available frames are identity mapped, writable and execute-never. Unreported and firmware-reserved RAM stays unmapped. The kernel and the BSP device ranges keep their own mappings.

- `Memory: FDT` requires a readable, 8-byte-aligned flattened device tree outside the live kernel and stack. The parser supports v17/last-compatible v16, up to 2 MiB, depth 64, and one- or two-cell addresses and sizes. It handles multiple root memory banks, the reservation map, static `/reserved-memory` entries (including `no-map` and reusable regions), `/chosen` initrd bounds and the DTB itself.
- `Memory: ATAG` supports the direct QEMU handoff at `0x100` (4 KiB readable area, CORE, MEM, optional INITRD2 and terminator). The reported size is ARM RAM, not total board memory.
- `Memory: none` means no inventory was accepted. Missing, malformed or unsupported records, including active size-only dynamic reservations, translated carveouts or extra ATAG types, disable frame allocation rather than publishing partial results. Kernel, stack and peripherals remain mapped. Firmware must still supply a valid readable pointer or zero, and must keep its live data out of the kernel and stack. HOS cannot safely probe arbitrary physical addresses.

**Allocation.** There is no global heap. Choose the smallest suitable storage lifetime:

| API | Ownership and exhaustion | Cost |
| --- | --- | --- |
| `memory::pool::Pool<T, N>` | `alloc(value)` returns a guard or `Err(value)` unchanged. Drop frees a slot; `into_inner()` transfers its value. | Inline slots, O(N) search, O(1) release |
| `memory::arena::Arena<N>` | `alloc(bytes, alignment)` lends disjoint mutable slices or returns `None` without advancing. Size must be positive and alignment a power of two. Exclusive `reset()` reclaims all bytes without clearing them. | Inline bytes, O(1) allocation and reset |
| `memory::alloc_frame()` | After initialization, returns `Option<Frame>`. `address()` exposes the address, not an initialized Rust reference. Keep the guard alive during use. Drop returns the frame; contents are not cleared. | 8 KiB free bitmap, bounded search from the earliest candidate word, O(1) release |

Pools and arenas are local, not `Sync`. Frame operations mask local IRQs on the calling core and serialize access across cores. Forgetting a pool or frame guard leaks its allocation. `stats()` reports capacity, current use, peak and failed requests in slots or bytes (including arena padding). `memory::frame_stats()` also reports free and reserved frame counts. Reserved counts cover only complete reported frames below the peripheral limit, not absent RAM or memory above that limit.

## Cooperative tasks

`src/runtime.rs` registers a fixed array of 1–64 tasks on core 0. Each index is a permanent ID in a 64-bit ready bitmap; bit 0 belongs to echo, bit 1 to completions and bit 2 to the UART transmit task. Each callback captures its own state and uses the shared kernel stack. No task heap, thread stack or periodic scheduler tick is required.

Publish the corresponding bit in `READY` to start a task or notify it from an interrupt. Repeated notifications coalesce, so store actual data in a queue. The dispatcher takes one snapshot and runs each selected task once in index order, with IRQs enabled. New notifications and yields go into the next snapshot. Only the empty check and `WFI` need to be atomic with respect to local IRQs.

Return one of the following from each bounded callback:

- `Step::Wait` — stay dormant until another notification.
- `Step::Yield` — run again next round, after other tasks in this round.
- `Step::SleepUntil(at)` — wake at an absolute counter deadline or on an earlier external notification. Starting the next turn drops the previous alarm. An already elapsed deadline schedules the next round without sleeping.

For example, to add another task inside `runtime::run`, register it after echo, completions and I/O:

```rust
let mut remaining = 3;
let mut worker = || {
  remaining -= 1;
  if remaining == 0 { scheduler::Step::Wait } else { scheduler::Step::Yield }
};
let mut scheduler = Scheduler::new(&READY, clock, [
  Task::new(budget, &mut echo),
  Task::new(budget, &mut completions),
  Task::new(budget, &mut io),
  Task::new(budget, &mut worker),
]);
READY.publish(1 << 3);
loop { dispatch(&mut scheduler); }
```

Task budgets are **diagnostic, not preemptive**. `scheduler.tasks[id].stats` records turns, total and maximum elapsed counter ticks (including time interrupted), and turns exceeding the budget. A task that never returns blocks every other foreground task. Use nonblocking I/O and return `SleepUntil` rather than calling `sleep_for` or `Alarm::wait` inside a callback. The shared alarm table holds 16 alarms, not 64. Failure to arm a task returns its ID and timer error to the kernel. I/O reports `TimerUnavailable` for the affected request; other tasks stop the kernel with a diagnostic rather than silently losing the wakeup.

## Asynchronous UART writes

After startup, any core can submit a PL011 write. The queue copies 1–64 bytes per request into one of eight static slots, including the active transfer and echo. The caller can immediately reuse its buffer. A single non-transferable transmitter claimed by core 0 services these requests in submission order. Workers publish the I/O ready bit and use the existing boot-core interrupt path, never the device registers.

```rust
use crate::io::{self, Report, Status};

fn finished(report: Report) {
  if report.status != Status::Accepted {
    // Only report.bytes bytes were accepted. Do not replay that prefix.
  }
}

let id = io::write(b"hello\n", None, finished)?;
// If no longer wanted, io::cancel(id) stops the remaining transfer.
```

- `io::write` takes an optional absolute physical-counter deadline, e.g. `Some(time::time_manager().deadline_after(duration)?)`. It returns an opaque ID or `Length`, `Deadline`, `Full` or `IdExhausted`. A rejected request queues no bytes and receives no callback. Yield before retrying a full queue.
- `io::cancel(id)` returns false for an unknown, already stopped or retired request. Cancellation is serialized with FIFO service; it cannot recall bytes that hardware accepted. A slot is reclaimed when the foreground task processes the cancellation. Stopped or expired followers can complete before a stalled head without reordering transmitted data.
- Accepted submissions deliver one `Report` via `Completion::Io` on core 0, with IRQs enabled and no queue lock held. A full completion channel retains one pending result and yields for space. `Accepted` means FIFO acceptance, **not** transmission of the final stop bit. Other outcomes are `Cancelled`, `TimedOut`, and `TimerUnavailable`. The report includes the ID, accepted byte count and elapsed counter ticks through terminal processing, not callback latency.
- The dispatcher checks deadlines before each byte. While waiting for TX it uses at most one shared alarm for the earliest deadline, including queued requests. An earlier wake cancels that alarm. Timeouts are cooperative, not hard real-time guarantees. Undated writes and echo require no alarm.
- `io::stats()` reports submitted and rejected writes, queue depth and peak, accepted bytes, completions, cancellations, timeouts, timer failures, FIFO stalls and total/maximum latency in counter ticks. Compare byte counts over a measured interval for throughput. Synchronous diagnostics are not included.

## UART interrupts and idle

Only core 0 services peripheral interrupts. The Pi 3 routes BCM peripheral IRQ 57 through the local GPU interrupt route. The Pi 4 uses GIC-400 SPI 121 (interrupt ID 153). The kernel takes ownership of the controller, routes UART and physical timer interrupts and unmasks only IRQs at EL1. Debug, SError and FIQ stay masked.

PL011 receive and receive-timeout interrupts move up to 32 bytes per handler into a static 256-byte queue. On overflow the oldest queued bytes are retained and new input is discarded. The handler never waits for input or prints. The echo task converts carriage return to newline and processes at most 16 characters per turn with a 1 ms budget. If the asynchronous queue is full, echo retains its batch until a slot is released. The TX task attempts at most 16 bytes of one request per turn. On a full FIFO or unfinished batch it enables TX readiness at the half-full threshold and rechecks the flags to avoid losing a drain transition. If space is already available with no pending interrupt it yields. Otherwise the ISR masks and acknowledges TX and wakes the task. RX and TX are serviced from one masked-status snapshot. There is no baud-rate retry timer. Boot and panic diagnostics still use synchronous TX; diagnostic writes bypass the queue and may interleave with asynchronous output.

When no tasks are ready, the foreground masks local IRQs across the bitmap check and `WFI`. An IRQ that arrives during this window stays pending and wakes the CPU. Restoring the IRQ mask lets the handler run before the next check. Local IRQ masking is not a substitute for cross-core mutual exclusion.

## Tickless time and deadlines

The EL1 physical counter runs continuously. HOS programs `CNTP_CVAL_EL0` only for the earliest outstanding deadline and disables `CNTP_CTL_EL0` when none remain. There is no periodic tick. The Pi 3 uses core 0's `CNTPNSIRQ` input (bit 1); the Pi 4 uses banked PPI 14 (GIC ID 30). The timer handler marks **all** due alarms ready and rearms the comparator before returning. No application code runs in the handler.

For blocking use **before** entering the scheduler, after IRQ setup, in a function returning `Result<(), crate::time::TimerError>`:

```rust
use core::time::Duration;

let clock = crate::time::time_manager();
let at = clock.deadline_after(Duration::from_millis(100))?;
let alarm = clock.schedule_at(at)?;
// Do other bounded work here. The deadline remains relative to the original sample.
alarm.wait();
clock.sleep_for(Duration::from_millis(10))?;
```

- `now()` and `schedule_at()` use absolute counter ticks, not nanoseconds or CPU cycles. `frequency()` returns ticks per second. Relative delays round fractional ticks up. Arithmetic overflow or crossing a possible 56-bit counter wrap returns `OutOfRange`.
- `schedule_at()` reserves one of 16 static slots or returns `Full`. `is_ready()` observes completion without consuming it. `wait()` consumes the alarm; dropping it early cancels it. Completed alarms retain their slots until consumed or dropped.
- `sleep_until(at)` and `sleep_for(duration)` use the same IRQ-safe `WFI` wait as the UART. Zero and elapsed delays return immediately. An unrelated wakeup does not complete a delay. UART reception continues during a blocking sleep, but the entire foreground waits. Scheduled tasks use the nonblocking `Step::SleepUntil` instead.
- Only Pi 3 GPIO initialization still spins for the two required microsecond delays before IRQs are enabled. Normal boot does not schedule demonstration timers.

## Editor and Cargo checks

`.zed/settings.json` configures rust-analyzer for the bare-metal Pi 3 target, matching `make`'s default. For Pi 4 analysis, replace `bsp_rpi3` with `bsp_rpi4` there and restart the language server. Select exactly one board; `--all-features` enables incompatible BSPs. The kernel doesn't use the standard Rust test harness; use `make test_unit` for host tests.

```sh
cargo check --target aarch64-unknown-none-softfloat --features bsp_rpi3
cargo check --target aarch64-unknown-none-softfloat --features bsp_rpi4
```

## Boot validation

Use nightly Rust with `aarch64-unknown-none-softfloat`, `llvm-tools-preview`, and `cargo-binutils` (`rust-objcopy`, `rust-nm`). The automated boot tests also require Python 3, the device tree compiler (`dtc`) for `test_memory`, and a native `qemu-system-aarch64` with the selected `raspi3b` or `raspi4b` machine.

```sh
make test_tools        # Native build commands and serial protocol via pseudo-terminals
make test_unit         # Host Rust tests only
make test_diagnostics  # Cargo BSP selection checks, no QEMU required
make test_entry        # Linked boot layout, instruction budgets and repeated exception recovery
make test_timers       # Separate one-shot timer image (default Pi 3; BSP=rpi4 for Pi 4)
make test_scheduler    # Cooperative tasks, UART and shared timer wakeups
make test_memory       # Synthetic FDT and unsupported-handoff boots
make test_smp          # Concurrent frame ownership, cooperative yields and targeted IPIs
make test_channels     # Frame round trip, completion wakeups and three-producer stress
make test_io           # PL011 interrupts, remote writes, timeouts and backpressure
make test BSP=rpi3     # Host and tool tests, BSP checks and all nine QEMU scenarios
make test BSP=rpi4     # Same checks for the Pi 4
```

`make test_diagnostics` checks that each board compiles on its own and that selecting neither or both produces exactly the expected `build.rs` error, without cascading compiler errors.

`make test_unit` includes simulated interrupt controllers, queue overflow and wraparound, IRQ mask restoration, spurious wakeups and the check-to-sleep race. `make test_boot` uses QEMU's TCG `int,in_asm` trace to check for `WFI` and repeated core 0 IRQ delivery. It verifies isolated bytes, binary bursts larger in total than the queue, and carriage-return conversion. `make test_exceptions` builds a separate image under `target/exception-test/`, checks recovery from the 8 GiB probe, then verifies the fatal 9 GiB abort report. Normal images never skip faulting instructions. Each emulator session has a 10-second timeout.

`make test_timers` builds under `target/timer-test/` without replacing the deployable image. It checks physical compare readback, tied and out-of-order deadlines, cancellation, capacity, and a 150 ms delay with intervening UART and timer IRQs. The test checks elapsed **guest** ticks, the IRQ count and serial echo after disarming. The timing tolerance allows for emulator latency; it is not a hardware latency guarantee.

`make test_scheduler` runs a separate image under `target/scheduler-test/`. Two stateful tasks demonstrate fair yielding, sharing one timer deadline, and reporting a budget overrun. The test requires UART echo while both tasks sleep and after they resume, and checks the IRQ count. The normal image has no demonstration tasks.

`make test_memory` uses a separate image under `target/memory-test/`. A two-byte `no-map` reservation crosses a frame boundary. The test probes both invalid translations, their mapped neighbors and the DTB, writes and reads both ends of an owned frame, checks reuse and exercises pool and arena allocation. A second boot adds an unsupported ATAG after a valid memory record and verifies zero capacity, an unmapped first unused page and continued UART readiness.

`make test_smp` builds under `target/smp-test/`. Three workers simultaneously hold distinct frame leases, reject timer registration, release their frames and resume yielded work. After an idle interval, a relay runs on cores 1, 2 and 3 in order. The test checks exactly two IRQs per worker, one timer and one UART IRQ on core 0, and live serial echo. Normal, timer and scheduler tests reject unexpected worker IRQs. All boot scenarios require the full online mask and verified stack guards.

`make test_channels` builds a separate image under `target/channel-test/`. It fills the completion queue, recovers a rejected frame, moves it to core 1 through SPSC and returns it to core 0 via a completion. The worker writes a pattern before transfer. Core 0 checks the address, data and allocator counts, then verifies 512 ordered results from each worker. The harness withholds UART input until those callbacks finish, checks IRQ counts and verifies echo afterward. Host stress tests also exercise 200,000 SPSC transfers and 40,000 concurrent MPSC sends.

`make test_io` uses a separate image in `target/io-test/`. It injects a full FIFO for alarm exhaustion and a 25 ms deadline using the real scheduler and physical timer. It then uses QEMU's real PL011 model for six 64-byte writes, a worker submission, cancellation, completion-channel saturation and echo recovery. QEMU must deliver exactly 18 TX refills, one deadline, one remote submission and one RX interrupt on core 0. This interrupt budget is for the emulator, not a physical-board throughput guarantee. Host tests cap queue storage at 1.5 KiB on the 64-bit host and check a 16-byte service budget, 10,000 interrupt cycles and 16,000 writes from four concurrent producers.

`Kernel init` measures elapsed architectural counter time from just after vector setup through MMU, driver and boot checks, before diagnostic output. It excludes firmware, assembly startup and serial printing. QEMU timings are not hardware benchmarks. Discovery uses firmware reports, not a physical RAM test or a measurement of worst-case stack usage.

### Physical UART smoke test (pending)

1. Run `make all BSP=rpi3` or `make all BSP=rpi4`. Copy the resulting root `kernel8.img` to a compatible Raspberry Pi firmware boot partition. Keep the matching firmware and board device tree.
2. Configure 64-bit boot and PL011 in `config.txt`: `arm_64bit=1`, `kernel=kernel8.img`, `enable_uart=1`, `init_uart_clock=48000000` (one setting per line). On Pi 4, use `enable_gic=1` for GIC routing. The bootstrap expects entry at EL2 and load address `0x80000`.
3. With power off, connect a **3.3 V** USB serial adapter: pin 6 to GND, pin 8 (TX) to adapter RX, pin 10 (RX) to adapter TX. Leave adapter power disconnected. Open the serial port at **921600 baud, 8N1**, no flow control or local echo, then power the Pi separately.
4. Check the board name, EL1, `SMP: online mask 0xf`, verification message, `Memory: FDT` with a plausible nonzero free count, `IRQ: Unmasked` and `HOS ready: UART echo`. Type `HOS42` and Return; expect one echo and a newline. Pause, then send another single byte to check wakeup. Record `Kernel init` over repeated cold boots for a board-specific baseline.

# Native development tools

Use GNU Make (including macOS 3.81), the Rust tools above and Python 3.9+ on macOS or Linux. HOS uses Python's standard library; no Docker, Ruby, gems or pip packages are needed. `make` builds `kernel8.img`; Cargo tracks `kernel.ld` directly. `make clean` removes the image and `target/`.

- `make check`, `make clippy` and `make doc` check, lint and open private API docs. `make readelf`, `make objdump` and `make nm` use `rust-readobj`, `rust-objdump` and `rust-nm` from cargo-binutils. Override `READELF_BINARY`, `OBJDUMP_BINARY`, `NM_BINARY` or `QEMU_BINARY` as needed.
- `make miniterm DEV_SERIAL=/dev/cu.usbserial-0001` opens the UART. Linux defaults to `/dev/ttyUSB0`. Choose your actual device and ensure you have read/write permission. Ctrl-C exits. The console retries after adapter removal. macOS uses `IOSSIOSPEED`; the adapter and driver must support 921600 baud.
- `make chainboot` builds and uploads the selected image, then opens the console. Start with a compatible tutorial chainloader installed, **not** the normal HOS image. Power on when prompted. The loader sends three consecutive `03` hex bytes, accepts a little-endian 32-bit size and replies `OK` before the payload. The request timeout starts at first input; a timeout or invalid reply stops the transfer. Reset the board and rerun after correcting the problem.
- `make jtagboot JTAG_BOOT_IMAGE=path/to/image` uploads a separately supplied JTAG bootstrap. `make openocd OPENOCD_ARG="-f interface.cfg -f board.cfg"` needs native OpenOCD and probe/board configs. `make gdb` and `make gdb-opt0` build isolated symbol images and launch `gdb-multiarch` (override `GDB` for another AArch64-capable debugger). Connect to your debug server from GDB.

`make test_tools` checks both boards' command lines, diagnostics, fragmented handshakes, binary transfer and console restoration. Its host regression budget is 5 seconds for 1 MiB plus a partial chunk over a local PTY; this tests buffering, not USB or board speed. PTYs have no baud clock; the Darwin ioctl arguments are checked with a mock.

# Licensing and contributions

The current HOS kernel remains available under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), including for commercial use. The noncommercial policy is for separately approved future components only. Read the [licensing boundaries](LICENSING.md) and [contribution policy](CONTRIBUTING.md) before submitting work.

# Credit

Thank you to **Andre Richter**, the **Rust Raspberry Pi OS Tutorials contributors**, and **RusPiRo**. Their work helped Bryan Maynard get HOS running on Raspberry Pi. Building our own implementations does not erase that history. See [people, source origins and license notices](THIRD_PARTY.md).

The native build and UART tools replace tutorial-derived Make, Docker, formatting, Ruby test and serial tooling, preserving the chainloader protocol. Historical notices for the removed tools (MIT OR Apache-2.0): Copyright (c) 2019-2023 Andre Richter <andre.o.richter@gmail.com> (test harness), Copyright (c) 2021-2023 Andre Richter <andre.o.richter@gmail.com> (boot test), Copyright (c) 2020-2022 Andre Richter <andre.o.richter@gmail.com> (serial tools and progress patch). The historical path and contributor record remains in `THIRD_PARTY.md`.
