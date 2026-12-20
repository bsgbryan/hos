# HOS licensing boundaries

## Effective terms

The current HOS source is offered under [MIT](LICENSE-MIT) **or** [Apache-2.0](LICENSE-APACHE), at the recipient's choice, subject to file-specific and third-party terms. See [the provenance record](THIRD_PARTY.md). Keep applicable notices and license texts with redistributions. Under Apache-2.0, mark changed files and follow section 4, including applicable NOTICE obligations.

Kenney's Micro Roguelike 1.4 artwork in `assets/kenney_micro-roguelike/`, the repacked art in `src/kenney.bin` and its embedded copy in graphical images retain the [upstream CC0 dedication](assets/kenney_micro-roguelike/License.txt). The kernel's software terms do not replace it. See [artwork credits](THIRD_PARTY.md#micro-roguelike-artwork).

This policy does not revoke prior grants. People may continue to use earlier permissive releases commercially under their existing terms. A copyright line, rewrite, Git commit, or absence of dependencies does not prove sole ownership.

## New, separately licensed components

Bryan Maynard has chosen a noncommercial community / separate commercial permission model for future HOS software that is cleared for it. The community terms for those components are the unmodified [PolyForm Noncommercial 1.0.0](LICENSES/PolyForm-Noncommercial-1.0.0.txt) ([SPDX reference](https://spdx.org/licenses/PolyForm-Noncommercial-1.0.0.html)). The model is **prospective and opt-in by component**, not a new condition on existing code. Including a license text here does not relicense any file.

| Scope | Effective terms |
| --- | --- |
| Current kernel, build tools, tests and HOS documentation | MIT OR Apache-2.0, subject to existing third-party terms |
| Inherited sources, Rust runtime, license texts and notices | Retain applicable upstream terms and attribution. See [the distribution review](PROVENANCE.md). |
| Components approved for PolyForm | **None at this revision.** No exclusive commercial rights over the current kernel are asserted. |

## Legion core

All HOS workspace members depend on the same reviewed [Legion revision](https://github.com/bsgbryan/legion/tree/58e3a396032e735eb9a30bcf1e20c832aaa27181). The first-party ECS extraction retains MIT OR Apache-2.0. The Legion compiler and future SDK are not kernel dependencies. Check both Git pins, grants and upstream notices before updating. Release copies must include the applicable license texts and notices; see [credits](THIRD_PARTY.md).

## Inventory review

Before implementation, follow [the mandatory review](AGENTS.md#mandatory-licensing-and-provenance-review). Name the existing component being extended and its terms, or document third-party evidence. For a new independent component, obtain Bryan Maynard's recorded approval **even for permissive terms** and verify the relevant permissions first. Stop on uncertainty. See the [v0.27 decision record](PROVENANCE.md#v0270-review). The [workspace review](PROVENANCE.md#workspace-review-after-v0270) separates native checks (`hos-host-tests`, `tests/Cargo.toml`) from the kernel (`hos`, `Cargo.toml`). The `hos-adventure` and `hos-explorer` image packages also use the same existing software. All four explicitly retain `MIT OR Apache-2.0` for existing software with the exceptions above. There is no workspace-wide license default. A Cargo feature is not a separate package, and moving files does not change rights. Before a future mixed release, isolate cleared components with accurate manifests and distribution notices; review the combined artifact too.

`make test_licensing` checks the working tree of a Git checkout, including non-ignored new files. The checkout scan has a five-second host regression budget; the stress test adds 10,000 synthetic unreviewed paths and checks recovery. A new locked Cargo dependency or workspace requires reviewing the package boundary and extending the checks. Review the staged diff separately and repeat on the exact clean release checkout. The [inventory](LICENSES/inventory.tsv) has one tab-separated row per path, including itself. `group` references the provenance record. `kind` identifies dual-licensed source, HOS documentation, build metadata, upstream/reference texts or Kenney art. It does not apply the terms of a quoted license to the document containing it.

- Add or move a row only after review. Record the evidence and exact paths, preserve notices, and extend the diagnostics for any new group or kind. Review deletions too. Never regenerate the inventory from an unreviewed checkout.
- `sha256` pins complete bytes for license texts, upstream assets, the repacked atlas and `THIRD_PARTY.md`. For source it pins the ordered attribution lines selected by `tests/licensing.py` (UTF-8, LF after each line); `-` means no pinned content. Inspect the actual diff and verify against upstream before changing a fingerprint. Check the SPDX line and Cargo terms independently.
- The gate catches drift, not deliberate coordinated edits, new logic inside existing files, ignored files or undisclosed dependencies. It does not inspect a published archive. Manually compare shipped image contents, runtime and notices with [the distribution checklist](PROVENANCE.md#before-distributing). `target/` builds, generated demo and save disks are not inventory rows; review them separately if bundled. Do not distribute user data.

## How to designate a component

1. Before publishing new, separable HOS software, document the human authors, AI involvement, source history and actual rights to grant both community and commercial terms. Obtain any needed written permissions from contributors; do not infer them from a pull request. Resolve uncertainties with the rightsholders and legal counsel. Until resolved, hold the component out of releases rather than guessing its license.
2. Record Bryan's approval, the responsible licensor, exact paths, first release and exceptions in the table above. Include `SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0` on covered files and a component notice naming the licensor and crediting contributors. Use plain-text `Required Notice:` lines for notices that must accompany redistribution under PolyForm. Never remove another person's notices to make a component eligible.
3. Keep the license text and required notices with distributions. Update package metadata, README, wiki and release inventory together. Do not ship a mixed package labeled solely MIT OR Apache-2.0. Never apply this process retroactively to material already shared under permissive terms.

### Commercial use and exceptions

HOS is Bryan Maynard's personal project. Bryan is the intended licensor only of material for which he holds the necessary rights. MayB Games is a potential commercial user, not an owner or licensor of HOS. It receives no special permission through that relationship. See the [decision record](PROVENANCE.md#personal-project-and-application-decision).

For a **designated** component, commercial activities outside the community grant, such as selling a device bundled with the component, require separate permission from its rightsholder. Contact [Bryan Maynard](mailto:bsgbryan@gmail.com) with the component, version and proposed use. A request is not a grant. A commercial agreement cannot override someone else's rights.

PolyForm is source-available, not OSI open source. It permits specified organizations' uses regardless of funding and does not limit fair use. It is **not** an absolute ban on all revenue-connected uses. If that distinction is unacceptable, obtain reviewed custom terms before designating a component. Independently written games do not become HOS code simply by running on HOS. Check separately for any bundled runtime, SDK, artwork or other copied material.
