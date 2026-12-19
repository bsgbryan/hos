# Welcome!

Hello there and welcome to HOS, thank you for stopping by!

Head over to the [Wiki](https://github.com/bsgbryan/hos/wiki) for info and/or if you're interested in contributing!

# Status

HOS boots to an interrupt-driven UART echo console. The Pi 3 and 4 images have been tested in QEMU, not yet on physical boards. `make qemu` starts the existing Docker-based Pi 3 session.

## UART interrupts and idle

Only core 0 runs. The Pi 3 routes BCM peripheral IRQ 57 through the local GPU interrupt route. The Pi 4 uses GIC-400 SPI 121 (interrupt ID 153). The kernel takes ownership of the controller, routes UART and physical timer interrupts and unmasks only IRQs at EL1. Debug, SError and FIQ stay masked.

PL011 receive and receive-timeout interrupts move up to 32 bytes per handler into a static 256-byte queue. On overflow the oldest queued bytes are retained and new input is discarded. The handler never waits for input or prints. The foreground converts carriage return to newline and echoes bytes using synchronous TX; it can still wait for space in the TX FIFO.

When the queue is empty, the foreground masks local IRQs across the queue check and `WFI`. An IRQ that arrives during this window stays pending and wakes the CPU. Restoring the IRQ mask lets the handler run before the next check. This protocol assumes one active core, not multicore mutual exclusion.

## Tickless time and deadlines

The EL1 physical counter runs continuously. HOS programs `CNTP_CVAL_EL0` only for the earliest outstanding deadline and disables `CNTP_CTL_EL0` when none remain. There is no periodic tick. The Pi 3 uses core 0's `CNTPNSIRQ` input (bit 1); the Pi 4 uses banked PPI 14 (GIC ID 30). The timer handler marks **all** due alarms ready and rearms the comparator before returning. No application code runs in the handler.

From foreground kernel code after IRQ setup, in a function returning `Result<(), crate::time::TimerError>`:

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
- `sleep_until(at)` and `sleep_for(duration)` use the same IRQ-safe `WFI` wait as the UART. Zero and elapsed delays return immediately. An unrelated wakeup does not complete a delay. UART reception continues during sleep, but foreground echo waits for the sleeper to resume. This is not a task scheduler.
- Only Pi 3 GPIO initialization still spins for the two required microsecond delays before IRQs are enabled. Normal boot does not schedule demonstration timers.

## Editor and Cargo checks

`.zed/settings.json` configures rust-analyzer for the bare-metal Pi 3 target, matching `make`'s default. For Pi 4 analysis, replace `bsp_rpi3` with `bsp_rpi4` there and restart the language server. Select exactly one board; `--all-features` enables incompatible BSPs. The kernel doesn't use the standard Rust test harness; use `make test_unit` for host tests.

```sh
cargo check --target aarch64-unknown-none-softfloat --features bsp_rpi3
cargo check --target aarch64-unknown-none-softfloat --features bsp_rpi4
```

## Boot validation

Use nightly Rust with `aarch64-unknown-none-softfloat`, `llvm-tools-preview`, and `cargo-binutils` (`rust-objcopy`). The automated boot tests also require Python 3 and a native `qemu-system-aarch64` with the selected `raspi3b` or `raspi4b` machine.

```sh
make test_unit         # Host Rust tests only
make test_diagnostics  # Cargo BSP selection checks, no QEMU required
make test_timers       # Separate one-shot timer image (default Pi 3; BSP=rpi4 for Pi 4)
make test BSP=rpi3     # Host tests, BSP checks, normal boot + serial I/O, exceptions and timers
make test BSP=rpi4     # Same checks for the Pi 4
```

`make test_diagnostics` checks that each board compiles on its own and that selecting neither or both produces exactly the expected `build.rs` error, without cascading compiler errors.

`make test_unit` includes simulated interrupt controllers, queue overflow and wraparound, IRQ mask restoration, spurious wakeups and the check-to-sleep race. `make test_boot` uses QEMU's TCG `int,in_asm` trace to check for `WFI` and repeated core 0 IRQ delivery. It verifies isolated bytes, binary bursts larger in total than the queue, and carriage-return conversion. `make test_exceptions` builds a separate image under `target/exception-test/`, checks recovery from the 8 GiB probe, then verifies the fatal 9 GiB abort report. Normal images never skip faulting instructions. Each emulator session has a 10-second timeout.

`make test_timers` builds under `target/timer-test/` without replacing the deployable image. It checks physical compare readback, tied and out-of-order deadlines, cancellation, capacity, and a 150 ms delay with intervening UART and timer IRQs. The test checks elapsed **guest** ticks, the IRQ count and serial echo after disarming. The timing tolerance allows for emulator latency; it is not a hardware latency guarantee.

`Kernel init` measures elapsed architectural counter time from just after vector setup through MMU, driver and boot checks, before diagnostic output. It excludes firmware, assembly startup and serial printing. QEMU timings are not hardware benchmarks. The boot checks sample stack, code, BSS and peripheral translations; they do not discover installed RAM or measure worst-case stack usage.

### Physical UART smoke test (pending)

1. Run `make all BSP=rpi3` or `make all BSP=rpi4`. Copy the resulting root `kernel8.img` to a compatible Raspberry Pi firmware boot partition. Keep the matching firmware and board device tree.
2. Configure 64-bit boot and PL011 in `config.txt`: `arm_64bit=1`, `kernel=kernel8.img`, `enable_uart=1`, `init_uart_clock=48000000` (one setting per line). On Pi 4, use `enable_gic=1` for GIC routing. The bootstrap expects entry at EL2 and load address `0x80000`.
3. With power off, connect a **3.3 V** USB serial adapter: pin 6 to GND, pin 8 (TX) to adapter RX, pin 10 (RX) to adapter TX. Leave adapter power disconnected. Open the serial port at **921600 baud, 8N1**, no flow control or local echo, then power the Pi separately.
4. Check the board name, EL1, verification message, `IRQ: Unmasked` and `HOS ready: UART echo`. Type `HOS42` and Return; expect one echo and a newline. Pause, then send another single byte to check wakeup. Record `Kernel init` over repeated cold boots for a board-specific baseline.

# Setup

### Steps to get `make miniterm` working on macOS Sequoia (v15)

Execute the following from the project root

1. `brew install rbenv ruby-build`
1. `rbenv init`
1. `rbenv install 3.1.7` (_this matches the version specified in .ruby-version_)
1. `bundle config build.serialport -- --with-cflags=-Wno-int-conversion` (_to work around a change introduced in Sequoia: [source](https://github.com/hparra/ruby-serialport/issues/74#issuecomment-2368049997)_)
1. `bundle install`

`make miniterm` should now work!

# Credit

HOS is being built on the great work of the [RusPiRo](https://github.com/RusPiRo) and [Rust Raspberry Pi OS Tutorials](https://github.com/rust-embedded/rust-raspberrypi-OS-tutorials) projects; thank you so much!
