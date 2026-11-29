# Arrow: cortex/early-reply

The early reply: a provisional think prepared on an early transcript, held until salience confirms it, and the interjected confirm. A leaf of the [cortex](../../intent/cortex/cortex-design.md) sub-HLD.

## Status

**MAPPED.** 44 specs: 44 implemented, 0 gaps, 0 deferred. The early reply (#225) is built; no audit pass has run on it yet.

Orientation:

- Design: [early-reply-design.md](../../intent/cortex/early-reply/early-reply-design.md); a released reply is an ordinary reply under the [line](line.md) leaf's rules.
- Cross-segment edges: salience sends the provisional `attention.focus` and the `attention.resolve` that confirms or withdraws it; event-bus defines both (BUS-EVT-052 to 060); working-memory renders the transient `[voice]` line and keeps the unfinished line of an interjection; control-plane's latency report reads `confirmedAt` and `heldAt`.

## Key Findings

1. **One held think at a time** — `held` in `cortex.ts` is the provisional think of a `provisional` `attention.focus` (`openHold`); its clauses are queued on the reply's `Line` (`heldOf`, `lineOut`) and published by `drain` on release, `releaseHeld` runs the mute and busy re-check, `endHeld` aborts the stream through its signal and publishes the no-line exit unless it is a replacement. `onResolve` matches `attention.resolve` by `utteranceId` and `seq`.
2. **Readings written into the specs** — the no-line result publishes only its status; a held think's end publishes no status of its own when a mute, pause or operator `say` ends it; `confirmedAt` is the time the resolve arrived; an interjected release takes the final's timing.

## References

### HLD
- docs/high-level-design.md (Segments table, brain: cortex)

### LLD
- docs/intent/cortex/cortex-design.md (sub-HLD)
- docs/intent/cortex/early-reply/early-reply-design.md

### EARS
- docs/intent/cortex/early-reply/early-reply-specs.md (44 specs, prefix `CTX-PROV`: 44 `[x]`, 0 `[ ]`, 0 `[D]`)

### Tests
`@spec CTX-PROV-` annotations are in:
- services/cortex/test/interject.test.ts
- services/cortex/test/mock.test.ts
- services/cortex/test/provisional.test.ts

### Code
`@spec CTX-PROV-` annotations are in:
- services/cortex/src/cortex.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Provisional think | CTX-PROV-001 to CTX-PROV-038 | 38 | 0 | 0 |
| Interjected confirm | CTX-PROV-INTJ-001 to CTX-PROV-INTJ-006 | 6 | 0 | 0 |

**Summary:** 44 specs: 44 implemented, 0 deferred, 0 gaps.
