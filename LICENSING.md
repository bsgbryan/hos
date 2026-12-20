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

### How to designate a component

1. Before publishing new, separable HOS software, document the human authors, AI involvement, source history and actual rights to grant both community and commercial terms. Obtain any needed written permissions from contributors; do not infer them from a pull request. Resolve uncertainties with the rightsholders and legal counsel. Until resolved, hold the component out of releases rather than guessing its license.
2. Record Bryan's approval, the responsible licensor, exact paths, first release and exceptions in the table above. Include `SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0` on covered files and a component notice naming the licensor and crediting contributors. Use plain-text `Required Notice:` lines for notices that must accompany redistribution under PolyForm. Never remove another person's notices to make a component eligible.
3. Keep the license text and required notices with distributions. Update package metadata, README, wiki and release inventory together. Do not ship a mixed package labeled solely MIT OR Apache-2.0. Never apply this process retroactively to material already shared under permissive terms.

### Commercial use and exceptions

For a **designated** component, commercial activities outside the community grant, such as selling a device bundled with the component, require separate permission from its rightsholder. Contact [Bryan Maynard](mailto:bsgbryan@gmail.com) with the component, version and proposed use. A request is not a grant. A commercial agreement cannot override someone else's rights.

PolyForm is source-available, not OSI open source. It permits specified organizations' uses regardless of funding and does not limit fair use. It is **not** an absolute ban on all revenue-connected uses. If that distinction is unacceptable, obtain reviewed custom terms before designating a component. Independently written games do not become HOS code simply by running on HOS. Check separately for any bundled runtime, SDK, artwork or other copied material.
