# Decision log

Decisions that change or refine the original requirements (`PLAN.md`) or the rules in
`AGENTS.md`. One entry per decision, newest last. An entry is never rewritten once merged: a
later decision that changes it gets its own entry and says which one it replaces.

Each entry gives the date, the status (proposed, accepted, implemented, replaced by …), the
context, the decision, its consequences and the related issues and pull requests.

---

## D-001 — Confidential meetings may get a summary, written by the local model only

- **Date**: 2026-12-01
- **Status**: accepted; implementation in progress (#507)
- **Replaces**: the summary part of "confidential meeting = no AI call" (`PLAN.md` §3 schema
  comment, §5 "no AI job", §7.1 "always, except for confidential meetings", §13 "Privacy" row;
  `SECURITY.md` "Confidential meeting"; the confidentiality texts of both READMEs and the UI).

### Context

A meeting (or a project) marked confidential gets no AI call at all: no summary, no
correlation, no question. The reason is that every AI call sends text to the vendor of the
user's agent CLI. Confidential meetings are precisely the ones whose summary users miss most
(HR interviews, salary reviews, client negotiations), and they end up with a raw transcript
only.

#507 adds an optional local model that writes summaries on the computer itself, with no
network call at run time. With it, a summary no longer implies that text leaves the computer.

### Decision

1. The rule becomes: **a confidential meeting or project makes no AI call that leaves the
   computer**.
2. A confidential meeting or project **may get a summary, written only by the local model**
   (#507). Never by a cloud agent, never by a cloud backup agent (#506), whatever the settings.
3. Everything else stays forbidden for confidential meetings and projects, even with the local
   model: correlation with code and repositories, questions (live or about past meetings),
   action checks, project status, `steno mcp` access, automatic export.
4. The behaviour is a setting, « Compte rendu local pour les réunions confidentielles »
   ("Local summary for confidential meetings"), **on by default once a local model is
   installed**, and can be turned off. With the setting off, or with no local model installed,
   confidential meetings get no summary, as before.
5. The guarantee is enforced in the core, not only in the UI: a confidential meeting's summary
   job can only run on the `local` adapter, and a test proves that it can never reach another
   adapter.

### Consequences

- `AGENTS.md` (non-negotiable rules), `SECURITY.md`, `README.md`, `README.fr.md`,
  `docs/contracts.md` and the UI texts that say confidential meetings get no summary are
  updated by the pull request that implements the local model (#507), so that the docs always
  describe what the code does.
- The summary of a confidential meeting is stored like any other summary: it follows the
  transcript retention, "Delete everything", backups (#163) and search exclusions of
  confidential meetings.
- A user who relies on "confidential = no summary at all" (for example to keep no written trace
  of a meeting) must turn the setting off; the release notes of the version that ships it say
  so.

### Related

Issues #507 (local model), #506 (quota and backup agent). Decided by the maintainer.
