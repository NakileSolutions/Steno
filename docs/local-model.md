# Local AI for the summaries: pipeline and evaluation

Issue #507. The local AI (`local` agent, helper `steno-llm`, llama.cpp) only writes meeting
summaries. It is supported for the summaries in 1.0 (D-007, `docs/decisions.md`); the models and
chips that are not measured yet are said where the measurements are. This page describes how a
summary is written and how the models of the catalogue
(`agent/local-models.json`) are measured. The numbers below are published in the catalogue
(`quality`) and shown in Settings → AI agent → Local AI.

## How a summary is written (`crates/steno-core/src/local_summary.rs`)

1. **Same inputs as the cloud agents**: the request built by `prompts::report` (project base
   context and language, meeting context, attached documents within the size limits, invited
   participants, speaker names, summary template, interface or project language, what earlier
   meetings of the project left open), with the instructions (`agent/INSTRUCTIONS.md`) as the
   system prompt. Added for the local model: the user's vocabulary (`audio.vocabulary`, spelling
   of names) and a few fidelity rules (no invented owner, date or decision; owner only when named;
   due date copied into the structured block; no code fence around the Markdown).
2. **Long meetings, map-reduce**: when the request does not fit in the model's context window
   (32k tokens, about 3 characters per token assumed, 7k kept for the answer), or the helper
   reports an overflow, the transcript is cut into parts of about 30,000 characters on line
   boundaries. Each part becomes timestamped notes (points, decisions, actions with owner and due
   date, questions) in JSON constrained to a schema; the summary is then written from those notes,
   which keep the `mm:ss` of each item so it stays traceable to the transcript.
3. **Constrained output**: the final ```` ```json ```` block is generated under a grammar built
   from `report::summary_schema()` (the `ReportJson` that `report.rs` parses), so it always
   parses. A Markdown wrapped in a code fence is unwrapped; an answer that is unusable (empty,
   no block, one line repeated) is asked again once with a reminder.
4. **Self-check**: every decision and action of the block is sent back to the model with the
   transcript lines that share its words (4 at most per item), in a short JSON pass: `keep`,
   `owner_ok`, `due_ok`. Rejected items are removed, owners and due dates that the excerpts do not
   support are cleared, and an owner who is neither the user, an invited participant, nor named in
   the transcript is cleared whatever the model says. When something changed, the « Décisions »
   and « Actions » sections of the Markdown are rewritten from the verified block.
   A check that confirms nothing about an item (its answer unreadable, or silent about the item)
   fails closed: the item stays, but its owner and due date only when its own transcript lines
   say them. Part notes that do not parse (a JSON cut by the token limit) are asked again once as
   two halves; still unreadable, the summary fails rather than leaving part of the meeting out.
5. **Scheduling**: one summary at a time (reserved before it starts); a summary waits until no
   meeting is being listened to, and is put back in the queue when listening starts between two
   of its steps; it runs at a lower priority (`nice -n 10`, all cores but one). At most 8 parts
   and 6 hours per summary.

## Evaluation

`crates/steno-cli/tests/local_eval.rs` (ignored test, it needs the helper and a model):

```bash
make llm
STENO_LLM=$PWD/target/release/steno-llm-runner STENO_EVAL_MODEL=ministral-3-8b \
  STENO_EVAL_MODELS=<folder holding the .gguf files> \
  cargo test -p steno-cli --test local_eval -- --ignored --nocapture
```

The 45-minute synthetic daily (`fixtures/daily-45min.jsonl`, made-up meeting: 488 sentences,
asides, an echo, a voice search and a voice note) is replayed through the whole pipeline with
the local AI as the main engine; the saved summary, decisions and actions are compared with
`fixtures/daily-45min-reference.json` (keywords, accents and case ignored):

| Metric | Weight | Definition |
|---|---|---|
| Sections | 15 | template headings present (« En bref », « Décisions », « Actions », « Questions ouvertes ») |
| Decision recall | 20 | reference decisions found among the saved decisions |
| Action recall | 30 | reference actions found among the saved actions |
| Owner accuracy | 15 | found actions with the right owner (« Moi » = the user) |
| Due accuracy | 10 | found actions with the right due date (none when none was said) |
| Action precision | 10 | saved actions that are reference actions |

**Threshold**: a model ships in the catalogue only with a score of **70/100 or more** and all of
these gates: no forbidden fact (the asides: « entretien annuel », « Julie », « réserver la
salle »), no invented owner (an owner who is not in the meeting), a structured block saved, and
the summary in the right language (French here).

## Results

Measured so far (this table is completed before this pull request leaves draft):

| Model | Language | Score | Gates | Time for the 45-min daily | Pipeline |
|---|---|---|---|---|---|
| Ministral 3 3B (Q4_K_M) | French | 92.5 / 100 (sections 1, decisions 1, actions 1, owners 0.67, due dates 1, precision 0.75) | passed | about 26 min | earlier revision, before the owner rule of step 4 |
| Qwen3 4B (Q4_K_M) | French, English | running | | | final |
| Ministral 3 3B (Q4_K_M) | French, English | queued | | | final |

The 8B and 14B entries are not measured on this machine (too slow on a shared 4-core CPU; their
`quality` stays empty and Settings says so). The catalogue's default model is chosen from these
measurements.

Machine: shared Linux x86-64 VM, 4 cores (AVX2), 15 GB, no GPU, other jobs running (load
average 4 to 7): the times are an upper bound.

### Apple Silicon (Metal), issue #1007

Apple M4 Max (14 CPU cores, 36 GB), macOS 26, helper built by `make llm` (Metal, every layer on
the GPU), Ministral 3 3B (Q4_K_M) downloaded from Settings' catalogue (SHA-256 checked):

| Measure | Result |
|---|---|
| Whole pipeline, 45-min daily (`local_eval`) | **0.8 min**, score 79.2 / 100 (sections 1, decisions 1, actions 0.67, owners 0.5, due dates 1, precision 0.67), gates passed |
| One generation: 11,116 tokens read, 1,122 written | 26.6 s: about 1,140 tokens/s read, 69 tokens/s written |
| Peak memory of the helper (`footprint`) | about 1.7 GB for one generation, 1.9 GB during the pipeline |
| CPU used by the helper | 2.8 s of CPU for 26.6 s: the GPU does the work, the app keeps its cores |
| Helper of the installed app (hardened runtime, `Steno.entitlements`) | same run, Metal used: no extra entitlement needed |

`steno doctor` estimates about 2 minutes for this model: its rates are those of an M1-class GPU
(`local_model::estimate_minutes`), so on a recent chip with many GPU cores the real time is
shorter. The 8B and 14B models, and base M1 / M2 chips, are not measured yet.
