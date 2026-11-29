# Arrow: cortex/checks

The checks a reply passes before it is spoken: the `cortex.critic` hook and the built-in repetition check. A leaf of the [cortex](../../intent/cortex/cortex-design.md) sub-HLD.

## Status

**MAPPED.** 28 specs: 28 implemented, 0 gaps, 0 deferred. The LLD has an open question: a reply a repetition hit leaves unspoken.

Orientation:

- Design: [checks-design.md](../../intent/cortex/checks/checks-design.md); where the checks sit in the order of a clause is the [cortex](../../intent/cortex/cortex-design.md) sub-HLD's, and how a critic's kind changes the publishing of clauses is the [line](line.md) leaf's.
- Cross-segment edges: region-hooks' `Module` runs the `cortex.critic` hook with its rules fallback; an `llm` critic calls model-backends; the repetition check compares against working-memory's `self` entries by what was heard.

## Decisions applied

Owner decision of 2026-11-01 on the audit questions that falls in this leaf (the others are in [think](think.md) and [context](context.md)):

1. **B10** Reply length → the llm critic enforces the prompt's one short spoken line. `CTX-CHECK-CRITIC-006`.

## Architecture

**Key Components:**
1. `critic.ts` — `createCritic`, the `cortex.critic` `Module` hook (rules pass-through, llm or http veto or rewrite) and `validate`.
2. `repeat.ts` — the word sets and the similarity of the repetition check; `cortex.ts` runs it before each clause.

## References

### HLD
- docs/high-level-design.md (Segments table, brain: cortex)

### LLD
- docs/intent/cortex/cortex-design.md (sub-HLD)
- docs/intent/cortex/checks/checks-design.md

### EARS
- docs/intent/cortex/checks/checks-specs.md (28 specs, prefix `CTX-CHECK`: 28 `[x]`, 0 `[ ]`, 0 `[D]`)

### Tests
`@spec CTX-CHECK-` annotations are in:
- services/cortex/test/cortex.region.test.ts
- services/cortex/test/cortex.stream.test.ts
- services/cortex/test/critic.test.ts
- services/cortex/test/repeat.test.ts

### Code
`@spec CTX-CHECK-` annotations are in:
- services/cortex/src/cortex.ts
- services/cortex/src/critic.ts
- services/cortex/src/repeat.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Critic | CTX-CHECK-CRITIC-001 to CTX-CHECK-CRITIC-013 | 13 | 0 | 0 |
| Repetition check | CTX-CHECK-REPEAT-001 to CTX-CHECK-REPEAT-015 | 15 | 0 | 0 |

**Summary:** 28 specs: 28 implemented, 0 deferred, 0 gaps.
