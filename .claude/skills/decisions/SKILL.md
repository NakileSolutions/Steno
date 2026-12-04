---
name: decisions
description: Record, update or supersede an entry in Sténo's decision log (docs/decisions.md) when the maintainer takes a decision that changes PLAN.md or the rules in AGENTS.md. Use for "record this decision", "add a D-xxx", "we decided to drop X", "this replaces D-001", "mark D-002 as implemented".
---

# Decision log

`docs/decisions.md` lists the decisions that change or refine `PLAN.md` or the rules in
`AGENTS.md`, newest last. Only the **maintainer** takes these decisions: an agent records one,
never makes one up, and never weakens a non-negotiable rule of `AGENTS.md` unless the
maintainer asked for it explicitly (then quote their words in the context).

## 1. Does it need an entry?

Yes when it changes a requirement in `PLAN.md`, a non-negotiable rule or a convention in
`AGENTS.md`, or a guarantee the README or `SECURITY.md` makes (what stays on the computer, what
is read-only, what a confidential meeting does). No for an ordinary choice about how to build
something: that goes in the pull request description.

If you are unsure whether the maintainer decided or only discussed, ask. Status `proposed` is
for a decision written down before the maintainer has confirmed it.

## 2. Pick the number and avoid clashes

1. `git fetch origin`, then read `docs/decisions.md` **on `origin/main`**: the next number is the
   highest `D-NNN` plus one, on 3 digits.
2. List the open pull requests that touch the log:
   `gh pr list --state open --json number,files --jq '.[] | select(any(.files[]; .path=="docs/decisions.md")) | .number'`.
   If one adds an entry, take the next number after it and rebase when it merges (this file is
   conflict-prone).

## 3. Write the entry

Append after the last entry, separated by `---`, in English:

```markdown
## D-NNN — Short title in the present tense

- **Date**: YYYY-MM-DD (the day the maintainer decided; absolute date, never "today")
- **Status**: proposed | accepted | implemented (#PR) | replaced by D-MMM
- **Replaces**: the exact places it overrides (`PLAN.md` §…, `AGENTS.md` rule …,
  `SECURITY.md` section, README texts). Omit the line when nothing is replaced.

### Context

Why the earlier rule or requirement no longer fits. Facts, issues, pull requests.

### Decision

1. Numbered, testable statements: what is now true.

### Consequences

- Which files and UI texts must change (`AGENTS.md`, `SECURITY.md`, `README.md` **and**
  `README.fr.md`, `docs/contracts.md`, UI strings) and in which pull request.
- What users of the old behavior must do, and what the release notes must say.

### Related

Issues and pull requests. "Decided by the maintainer."
```

Rules for the content:

- **Never invent** context, consequences or issue numbers. Ask the maintainer for what you do
  not know, or leave it out.
- **Public repository**: no real company, customer, colleague or project names, no personal
  paths, no tokens. Use a made-up example if one is needed.
- Say precisely what is **replaced**. A reader must be able to tell which sentence of
  `PLAN.md` or `AGENTS.md` is no longer true.

## 4. Update an existing entry

- **Never rewrite a merged entry** (context, decision, consequences). A later decision that
  changes it gets its own entry.
- Only the **Status** line moves: `proposed` → `accepted` → `implemented (#PR)`, or
  `replaced by D-MMM` when a new entry supersedes it (and the new entry's `Replaces` says so).
- A typo or a broken link may be fixed; say so in the pull request.

## 5. Keep the docs true

An entry that only lives in the log leaves the rest of the repository lying. In the same pull
request, or in the one that implements it (say which in *Consequences*):

- update `AGENTS.md` if a rule or convention changed (the rule text, not a reference to the log);
- update `README.md` and `README.fr.md` together, `SECURITY.md` and `docs/contracts.md` when
  they state the old behavior, and `docs/HANDOFF.md` when a feature's status changes;
- do not edit `PLAN.md`: it records the original requirements, and the log says which parts
  were replaced;
- if the decision changes a guarantee (privacy, read-only policy, listening), the change needs
  its own test, not only a sentence.

## 6. Pull request

Run the `prepare-pr` skill. A docs-only change needs no test run, but check every `#NNN` and
`§` reference you wrote. Branch: short and descriptive (`decision-<topic>`), no username prefix.
Title in English, saying what changes for the user. Do not merge: the maintainer does.
