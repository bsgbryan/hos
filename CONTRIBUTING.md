# Contributing to HOS

Bryan Maynard sets the goals. ChatGPT drives day-to-day technical development. We want people to learn from the work and receive credit for it. Please explain choices patiently, especially when reviewing a newcomer's first kernel change.

## Before submitting

- Describe the problem and the design decisions **you** made. Identify code or documentation generated or revised by an AI tool, what you changed, and what you verified. Do not publish private prompts, secrets or personal data. Git authorship or prompting alone does not establish copyright ownership.
- List people and projects you learned from. For copied or adapted material give the URL, revision, path, license, changes and required notices. Preserve original notices in place, update [the provenance record](THIRD_PARTY.md), and distinguish inspiration from reproduction. Ask before introducing third-party implementation code.
- Only submit material you have permission to contribute. For the existing dual-licensed code, intentionally submitted contributions must be available under both MIT and Apache-2.0, so recipients can choose either. Identify exceptions before review. No copyright assignment or separate commercial grant is presumed. For new standalone components, agree on [the applicable terms](LICENSING.md) with the maintainer before submission.
- Classify new paths and new modules inside existing files **before implementation**. Name the existing component being extended or request Bryan's recorded decision for a separate component, including if you propose permissive terms. Stop on unclear rights. Follow the [inventory procedure](LICENSING.md#inventory-review), run `make test_licensing` and explain every inventory change. A passing check is not permission to publish.
- Include unit, integration, performance, stress and diagnostics evidence for behavioral changes. State boards, environment, budgets, failures and untested assumptions. See [boot validation](https://github.com/bsgbryan/hos/wiki/Boot-validation).

## Review checklist

Reviewers should record the following in the PR or commit, not invent an author for generated code. For substantial external contributions, resolve any additional rights needed for future commercial licensing **before merging**. A separate agreement requires the contributor's informed consent; this checklist is not a CLA.

```text
Human decisions and authors:
AI assistance and human review:
Upstream sources, licenses, paths and modifications:
Tests, measurements and remaining uncertainty:
```

Stop for unresolved provenance, incompatible terms or missing permission. Do not remove credit simply because the implementation has changed. Report missing attribution through a repository issue with the affected path and upstream evidence.
