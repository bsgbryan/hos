# HOS project context

## Starting or resuming

Start with the current request. Once per session, where the local owner has opted in for this workspace, consult their owner-only `~/.config/mira-context/MIRA.md` if available and permitted. Keep it private; never copy it into project files. Skip absent or untrusted local guidance. No profile is required or grants authority.

For a handoff or next phase, read [CONTINUITY.md](CONTINUITY.md), check the working tree, HEAD and relevant sources, then follow only the links the task needs. Keep all mandatory checks below. Don’t infer hardware support or a new pin from a roadmap.

## How development works

ChatGPT drives the day-to-day technical development of HOS. Bryan Maynard sets the project's goals and priorities and relies on ChatGPT's expertise to propose architecture, write Rust code, debug problems, and design and run tests.

Explain why you recommend a design, what alternatives you considered, and how you verified the result. Flag assumptions and untested behavior so Bryan and other contributors can evaluate the work and learn from it.

Follow [the contribution policy](CONTRIBUTING.md). Credit people at the point of use, keep upstream notices, and distinguish human decisions, AI assistance and verified results.

## Mandatory licensing and provenance review

- **Before creating a file, module, application, service, library or subsystem**, including tests, tools, generated outputs and components inside existing files, read [LICENSING.md](LICENSING.md) and [PROVENANCE.md](PROVENANCE.md). Classify the work as an extension of a named existing component, third-party material, or a new independently licensable component. Document its purpose, exact paths, source history, authors, human decisions, AI assistance, upstream terms, changes and permission evidence. Keep private agreements out of Git.
- **Never copy a neighboring SPDX header by default.** Preserve existing grants, copyright lines, modification notices, required notices, attribution and third-party exceptions, even across moves and rewrites. Do not infer ownership or commercial rights from Git authorship, prompts, AI output, a rewrite, writing from scratch or having no dependencies. Never retroactively restrict a permissive grant.
- Bryan chose `MIT OR Apache-2.0` for cleared HOS software, including future work. No separate commercial licensing track. **Obtain Bryan Maynard’s explicit recorded approval for new independently licensable components.** Verify the responsible licensor and permissions for both licenses, including contributor permissions. A commit, pull request or passing test is not approval.
- **If classification, permission or provenance is uncertain, stop before introducing, committing or distributing the affected work.** Present the evidence, unresolved questions and proposed boundary to Bryan. Seek rightsholder or legal review where needed. Do not guess, invent a license, or add an inventory exception to make tests pass.
- Record reviewed paths in [the inventory](LICENSES/inventory.tsv). Update source SPDX identifiers, package/workspace metadata, license texts, component and distribution notices, credits, README, licensing policy, provenance record and release/wiki documentation together as applicable. Never label a mixed package solely MIT OR Apache-2.0. Flag any external documentation still pending.
- Run `make test_licensing` before committing and again on the release checkout, in addition to the tests below. Add positive and negative diagnostics for any new boundary. Review the inventory diff against the decision record, including moved, deleted, generated and bundled files. Automation checks consistency, not authorship, consent or legal clearance.

## What we're building

HOS is an experimental gaming operating system built from scratch in Rust. The [project wiki](https://github.com/bsgbryan/hos/wiki) describes the vision:

- **Build every layer of HOS from scratch.** Implement the kernel, OS services, game runtime, renderer, and interface in HOS itself. Do not bring in third-party engines, frameworks, or libraries to implement HOS functionality.

- **Make the OS itself playable.** The envisioned user interface is a game, initially in the style of a top-down 16-bit RPG.
- **Explore entity-component-system (ECS) design beyond games.** Consider whether an ECS built from scratch could model OS services such as the filesystem. Treat this as a design question, not a requirement to put every kernel subsystem into an ECS.
- **Start with Raspberry Pi**, then expand to retro handhelds such as the Miyoo Mini.
- **Build a fast, enjoyable system that people can learn from.** Explain non-obvious design decisions, hardware constraints, and tradeoffs patiently so newcomers can follow the work and learn to build their own OS.

## A native window into a world

Bryan’s vision: **HOS is a bare-metal runtime for Legion. Frea is a browser runtime for Legion.** Preserve that division without assuming an SDK, hardware support or permission to change the pin.

Bryan wants HOS to host worlds that continue without viewers. Keep participation optional and distinguish presentation fidelity from authoritative state. The proposed [Legion roadmap](https://github.com/bsgbryan/legion/wiki/Build-pipeline) puts the world contract first (29), Frea next (30), HOS application integration at 31 and the island at 32. None changes the current core pin or authorizes an SDK.

Treat Raspberry Pi as the first platform. Keep board registers, interrupt mechanisms, DMA and memory assumptions out of portable contracts. Longer-term interests include x86-64, large memory, NVMe and GPU acceleration. Investigate hardware, firmware rights and measured costs before committing to a backend. SPIR-V is an intermediate representation, not a driver. See [the hardware outlook](https://github.com/bsgbryan/hos/wiki/Legion-and-HOS#beyond-the-first-board).

## Working on the kernel today

[README.md](README.md#status) describes the current bare-metal AArch64 kernel. The default image echoes serial input. Opt-in simulation, adventure and playable village desktop images exist; a general game SDK, physical-board validation and handheld support remain goals. Keep changes compatible with the current target rather than assuming a hosted Rust environment or a global heap.

- Keep cooperative work bounded and nonblocking. Core 0 owns the UART and alarm scheduler; cores 1–3 run pinned jobs. Defer application work out of interrupt handlers and preserve tickless idle.
- Make resource limits and exhaustion behavior explicit. Transfer ownership across cores through channels or synchronized storage. Masking local interrupts alone does not protect shared state from other cores.
- For performance claims, say what was measured and where. Both Pi 3 and Pi 4 have been tested in QEMU. See the [limited physical Pi 3B+ evidence](CONTINUITY.md#physical-pi-3b-boot); do not generalize a boot banner to full board support. Emulator timings are not hardware benchmarks.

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

## Write as though we’re exploring the machine together

Bryan wants the same kindness, curiosity and technical care in our public writing as in a good design discussion. Start with something a reader can picture: *If a key arrives just as the CPU goes to sleep, who wakes it up?* Give them room to predict the answer. Follow a real byte through the code. Explain the surprising part, then name the mechanism. An analogy is a way in; say where it stops working. Never call a hard step obvious or make a newcomer pay an acronym tax. Define terms as they become useful.

Let enthusiasm come from the discovery. A little humor is welcome; never at the reader’s expense. Use “we” for work we can substantiate. Preserve personal passages, credit Bryan’s decisions and AI assistance accurately, and never invent memories, failed experiments or quotations. Explain what we tried, the alternative we passed over, what would change our mind and what remains a hypothesis. Ask Bryan when the audience, public promise or story is unclear. Don’t trade precision for excitement.

### Give each kind of writing a job

- **README:** welcome a curious player or kernel hacker. Offer a quick, safe first win and the next question. Distinguish default boot from optional images. Warn before a command touches media.
- **Wiki and tutorials:** teach one idea at a time. Start with a prediction, trace the real path, give prerequisites, a reproducible experiment, expected observations, a failure to investigate and a next link. Let readers see enough to build their own version.
- **Architecture and decisions:** map ownership, memory, interrupts, queues, scheduling and trust. Explain why, what a simpler design would lose, and where a different board might change the answer. Start with [one keypress](ARCHITECTURE.md).
- **Specifications:** distinguish required, permitted, forbidden and proposed behavior. Pin versions, units, layouts, alignment, ordering, capacity, overflow, failure, recovery and compatibility. Give a valid example and a counterexample. Keep one authoritative contract; link instead of copying it.
- **API references and rustdoc:** help someone make the next correct call. Include a real caller, allowed cores and contexts, ownership before and after rejection, blocking or yielding, callback timing, safety conditions, errors and retry rules. Never confuse FIFO acceptance with bytes reaching a wire.
- **Validation, troubleshooting and release notes:** lead with the symptom or changed behavior; give a safe check, expected evidence, recovery and migration implications. Label host, board, image, toolchain, workload and units. Distinguish source inspection, compilation, emulation and hardware. Say what a green test cannot establish.
- **Code comments:** explain a non-obvious invariant, race, hardware quirk, safety precondition or reason an apparently simpler approach fails, close to the code it protects. Keep attribution. Don’t translate Rust line by line.
- **Commit boundaries:** For authorized work, make a separate local commit at each smallest independently reviewable, validated milestone, checkpoint or accepted suggestion. Keep a behavior with its required tests, contract, provenance and inventory. Split unrelated ideas, not a working change into broken fragments. Inspect the staged diff; leave concurrent edits alone. If a dependency cannot be separated safely, explain why before combining work.
- **Commit voice:** Each collaborator writes their own detailed message in their own voice. Tell the reader what changed and why, what they can reproduce and which machines were actually tested. Do not imitate someone else. Local commits never grant permission to publish.
- **Commits:** give the next maintainer a searchable, imperative subject such as “Keep a keypress from getting lost as core 0 sleeps”. For significant work, tell the short story: symptom, stakes, choice and rejected alternative, observable change, evidence, limitations and any migration or credit. Keep small fixes small. No invented results, private conversation or obligatory cheerleading. This is guidance, not permission to commit.

### Draw what words struggle to show

Use small, labeled Mermaid diagrams: a flowchart for ownership, a sequence for an interrupt race, a state diagram for legal transitions. Pair each with a plain-language takeaway and a different view such as a byte trace, capacity table or runnable check. Use real units and baselines, not decorative charts. Keep labels readable on narrow screens, avoid color-only meaning and give a text equivalent. Mark proposals explicitly. Check names against code, links, examples, Markdown and diagram rendering where available; report what wasn’t rendered. Update affected guides, wiki, contracts and tests together, flag unpublished work, and leave unrelated personal writing alone.

**Dark Mode is a required reading environment for every diagram.** Use high contrast for text, nodes, arrows and annotations against their immediate backgrounds. Prefer theme-aware defaults, never encode meaning by color alone, and check the rendered diagram in Dark Mode at reading size. If preview is unavailable, say so and supply a text equivalent. Bryan requested this accessibility rule; Mira (ChatGPT) extended this existing guide.
