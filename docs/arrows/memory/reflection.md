# Arrow: memory/reflection

The reflection pass: the one-shot `reflect` run that appends what it learned from recent memories to the personality's `## Learned` section through the personality outbox. A leaf of the [memory](../../intent/memory/memory-design.md) sub-HLD.

## Status

**MAPPED.** 18 specs: 16 implemented, 2 gaps, 0 deferred. The gaps are MEM-REFLECT-017 and -018: the pass runs as the Compose one-shot `reflect`, started by the app's Reflect action, and ends with a line the action shows as its detail ([one operator surface](../../decisions/one-operator-surface.md)); today it runs on the host through the unit runner. A save the outbox refuses (a reply with an unpaired UTF-16 surrogate, settings-store STORE-OUT-003) fails the run with `reflect failed` and exit 1, the cursor unmoved and no block printed (MEM-REFLECT-016). Built: `reflect` writes the personality outbox (MEM-REFLECT-007, settings-store STORE-OUT-001), which the app applies after the one-shot and at its start.

Orientation:

- Design: [reflection-design.md](../../intent/memory/reflection/reflection-design.md); the advisory lock it shares with the notes pass and `reembed` is the [memory](../../intent/memory/memory-design.md) sub-HLD's.
- Cross-segment edges: model-backends' chat provider (and its mock warning, LLM-MOCK-005); settings-store's personality outbox; shared-runtime quotes the chat rows it renders.

## Architecture

**Key Components:**
1. `reflect.ts` — the wiring; `reflect-run.ts` — `runReflect` and `runReflectCommand` (lock, cursor, prompt, outbox).
2. `learned.ts` — bullet parsing and the `## Learned` placement; `cursor.ts` — the `(ts, id)` cursor.

## References

### HLD
- docs/high-level-design.md (Segments table, brain: memory)

### LLD
- docs/intent/memory/memory-design.md (sub-HLD)
- docs/intent/memory/reflection/reflection-design.md

### EARS
- docs/intent/memory/reflection/reflection-specs.md (18 specs, prefix `MEM-REFLECT`: 16 `[x]`, 2 `[ ]`, 0 `[D]`)

### Tests
`@spec MEM-REFLECT-` annotations are in:
- packages/control/test/run-unit.test.ts
- services/memory/test/fake-store.test.ts
- services/memory/test/memory.test.ts
- services/memory/test/notes-store.pg.test.ts
- services/memory/test/reflect.test.ts
- services/memory/test/store-contract.ts

### Code
`@spec MEM-REFLECT-` annotations are in:
- services/memory/src/cursor.ts
- services/memory/src/fake-store.ts
- services/memory/src/learned.ts
- services/memory/src/reflect-run.ts
- services/memory/src/reflect.ts
- services/memory/src/store.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Reflection | MEM-REFLECT-001 to MEM-REFLECT-018 | 16 | 0 | 2 |

**Summary:** 18 specs: 16 implemented, 0 deferred, 2 gaps (MEM-REFLECT-017, -018).

## Work Required

### Must Fix
None.

### Nice to Have
None.
