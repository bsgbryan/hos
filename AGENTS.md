# HOS project context

## How development works

ChatGPT drives the day-to-day technical development of HOS. Bryan Maynard sets the project's goals and priorities and relies on ChatGPT's expertise to propose architecture, write Rust code, debug problems, and design and run tests.

Explain why you recommend a design, what alternatives you considered, and how you verified the result. Flag assumptions and untested behavior so Bryan and other contributors can evaluate the work and learn from it.

Follow [the contribution policy](CONTRIBUTING.md). Credit people at the point of use, keep upstream notices, and distinguish human decisions, AI assistance and verified results.

Check [licensing boundaries](LICENSING.md) before adding a component. Preserve existing grants. For new standalone work, resolve provenance and approval before assigning a license. Never infer ownership from a rewrite or an AI-generated patch.

## What we're building

HOS is an experimental gaming operating system built from scratch in Rust. The [project wiki](https://github.com/bsgbryan/hos/wiki) describes the vision:

- **Build every layer of HOS from scratch.** Implement the kernel, OS services, game runtime, renderer, and interface in HOS itself. Do not bring in third-party engines, frameworks, or libraries to implement HOS functionality.

- **Make the OS itself playable.** The envisioned user interface is a game, initially in the style of a top-down 16-bit RPG.
- **Explore entity-component-system (ECS) design beyond games.** Consider whether an ECS built from scratch could model OS services such as the filesystem. Treat this as a design question, not a requirement to put every kernel subsystem into an ECS.
- **Start with Raspberry Pi**, then expand to retro handhelds such as the Miyoo Mini.
- **Build a fast, enjoyable system that people can learn from.** Explain non-obvious design decisions, hardware constraints, and tradeoffs patiently so newcomers can follow the work and learn to build their own OS.

## Working on the kernel today

[README.md](README.md#status) describes the current bare-metal AArch64 kernel. The game runtime, playable UI, and handheld support are goals, not existing capabilities. Keep changes compatible with the current target rather than assuming a hosted Rust environment or a global heap.

- Keep cooperative work bounded and nonblocking. Core 0 owns the UART and alarm scheduler; cores 1–3 run pinned jobs. Defer application work out of interrupt handlers and preserve tickless idle.
- Make resource limits and exhaustion behavior explicit. Transfer ownership across cores through channels or synchronized storage. Masking local interrupts alone does not protect shared state from other cores.
- For performance claims, say what was measured and where. Both Pi 3 and Pi 4 have been tested in QEMU; physical board validation is still pending. Emulator timings are not hardware benchmarks.

## Validation

**Every addition or change to behavior requires thorough automated unit, integration, performance, stress, and diagnostics tests.** Add or update tests in all five categories, run them, and report the results. If a test cannot run, explain why and identify what remains unverified.

- **Unit tests:** Check expected results, boundary conditions, and error handling in isolation.
- **Integration tests:** Verify end-to-end behavior across affected components and supported boards.
- **Performance tests:** Measure relevant costs such as latency, throughput, or memory use against a documented baseline or budget. Record the test environment.
- **Stress tests:** Exercise sustained load, contention, and resource exhaustion. Verify correctness under pressure and recovery when the load subsides.
- **Diagnostics tests:** Verify that invalid configurations and failure conditions produce the expected compiler or runtime diagnostics without unrelated or cascading errors. Check that valid cases produce no unexpected warnings or errors.

Select exactly one board feature (`bsp_rpi3` or `bsp_rpi4`), never `--all-features`. Zed and Make default to Pi 3.

- Run `make test_unit` for host tests and `make test_diagnostics` for board selection checks.
- For kernel behavior changes, use the relevant [boot tests](https://github.com/bsgbryan/hos/wiki/Boot-validation). Run `make test BSP=rpi3` and `make test BSP=rpi4` for full coverage of both emulated boards.
