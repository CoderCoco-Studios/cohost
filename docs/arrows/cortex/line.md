# Arrow: cortex/line

A reply as one spoken line: streaming it a clause at a time, releasing it when its players have finished, what a failed sink records, stopping the cortex's own line on a mute or pause. A leaf of the [cortex](../../intent/cortex/cortex-design.md) sub-HLD.

## Status

**MAPPED.** 62 specs: 62 implemented, 0 gaps, 0 deferred. The LLD has an open question: a stop while a think is in flight.

Orientation:

- Design: [line-design.md](../../intent/cortex/line/line-design.md); the order of a clause's checks and the no-progress valve are the [cortex](../../intent/cortex/cortex-design.md) sub-HLD's.
- Cross-segment edges: event-bus defines streamed lines (`more`, `brain.clause`, `through`, `cut`); model-backends streams the reply under its timeouts; voice's sinks report `voice.playing`, `voice.done` and `voice.failed` and obey `voice.stop`; working-memory keeps the line's `self` entry (`extendSelf`, `markHeard`).

## Streamed reply

Design: LLD Streaming the reply and Releasing a streamed line; the critic and the repetition check are the [checks](checks.md) leaf's. `services/cortex/src/clauses.ts` holds the pure parts: `readHead` (the leading `Name:`, `[emotion]` and `[gesture:name]`, decided at the first non-tag character, at 80 characters, or at the end), `cutClause` (boundaries, `clause_min_chars`/`clause_max_chars`, bracketed spans) and `cleanClause`. `cortex.ts` `readReply` reads `llm.stream` under an `AbortSignal`: with a `rules` critic each clause is checked as it arrives (critic on the first clause only, then repetition, then the mute and busy re-check) and published; with an `llm` or `http` critic the whole reply is read, criticised once and then cut. The first clause is `brain.say` (`more` unless it is the whole reply); later clauses are `brain.clause` with `seq` from 1; exactly one closing `brain.clause` (`last`, `through`, optional `cut`: `repeat`, `muted`, `busy`, `length`, `stopped`) closes each line that had `more`. `closeLine` aborts the stream before the closing event. `stop()` is async and closes an open line as `stopped`. The cortex's own `brain.clause` extends its working-memory line (`extendSelf`). `trackLlm` in `startup.ts` tracks `stream()` outcomes (CTX-THINK-HEALTH-003). A reply line's release record (`Pending`, `armValve`, `settle`) releases a streamed line by its players' completion, by the claim window and failure condition, or by the valve; released lines are kept in `retired` (bounded) until their closing clause reads back, so a `voice.failed` queued before the release still applies its mark and a late failure still judges who played (CTX-LINE-REL-016, CTX-LINE-FALL-009).

A round that offers no tools ends its text at the first newline and aborts the stream (CTX-LINE-STREAM-004); a round that offers tools is read to its end (the [tools](tools.md) leaf).

## Architecture

**Key Components:**
1. `clauses.ts` — `readHead`, `cutClause` and `cleanClause`, the pure parts of the clause rule.
2. `cortex.ts` — `readReply` (reading the stream and publishing clauses), `closeLine`, the release record (`Pending`, `armValve`, `settle`, `retired`), the stop on a mute or pause and the handling of `voice.stop`.

## References

### HLD
- docs/high-level-design.md (Segments table, brain: cortex)

### LLD
- docs/intent/cortex/cortex-design.md (sub-HLD)
- docs/intent/cortex/line/line-design.md

### EARS
- docs/intent/cortex/line/line-specs.md (62 specs, prefix `CTX-LINE`: 62 `[x]`, 0 `[ ]`, 0 `[D]`)

### Tests
`@spec CTX-LINE-` annotations are in:
- services/cortex/test/cortex.release.test.ts
- services/cortex/test/cortex.stream.test.ts
- services/cortex/test/fallback.test.ts
- services/cortex/test/provisional.test.ts
- services/cortex/test/tools.test.ts

### Code
`@spec CTX-LINE-` annotations are in:
- services/cortex/src/clauses.ts
- services/cortex/src/cortex.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Streamed reply | CTX-LINE-STREAM-001 to CTX-LINE-STREAM-037 | 37 | 0 | 0 |
| Releasing a streamed line | CTX-LINE-REL-001 to CTX-LINE-REL-016 | 16 | 0 | 0 |
| Failed sinks | CTX-LINE-FALL-008, 009, 011, 012 | 4 | 0 | 0 |
| Stopping its own line | CTX-LINE-CTRL-008 to CTX-LINE-CTRL-011, CTX-LINE-EVT-013 | 5 | 0 | 0 |

**Summary:** 62 specs: 62 implemented, 0 deferred, 0 gaps.
