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
