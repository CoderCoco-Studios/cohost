# Arrow: memory/runtime

The memory service as a process: its consumer groups, the stores and their schema, backend and embedder selection, re-embedding, startup and shutdown, and health. A leaf of the [memory](../../intent/memory/memory-design.md) sub-HLD.

## Status

**MAPPED.** 34 specs: 34 implemented, 0 gaps, 0 deferred. Built. The one-shots log a configuration failure and exit 1 (MEM-RT-START-007); `reembed` is the Compose one-shot the app's Re-embed action starts (MEM-RT-REEMBED-001).

Orientation:

- Design: [runtime-design.md](../../intent/memory/runtime/runtime-design.md); the event table, the durable start and the principles it carries out are the [memory](../../intent/memory/memory-design.md) sub-HLD's.
- Cross-segment edges: shared-runtime's `runService` and heartbeat; event-bus subscriptions in `resume` with `onReady`; model-backends' `Ollama` and `HashEmbedder`; region-hooks' `hookHealth` and `pingHooks`; control-plane's manifest and heartbeat contract; settings-store's credentials message, which the one-shots wait for before loading their projection (STORE-DLV-004, `oneshot.ts`).

## Choices

- No Postgres migration: pre-alpha, so an existing dev `memories` table must be recreated to gain the chat columns (MEM-RT-STORE-004).

## Architecture

**Key Components:**
1. `main.ts`, `startup.ts` — `runMemory` on `runService`, the Ollama wait, the init retry and the subscriptions; `health.ts` — `MemoryHealth`.
2. `backend.ts` — `createMemoryEmbedder` and `createStore`; `store.ts` — the Postgres `MemoryStore` (`init`, `connect`, `reembed`); `fake-store.ts` — `InMemoryStore`.
3. `reembed.ts`, `reembed-run.ts` — the `reembed` one-shot; `oneshot.ts` — the one-shots' config load.

## References

### HLD
- docs/high-level-design.md (Segments table, brain: memory)

### LLD
- docs/intent/memory/memory-design.md (sub-HLD)
- docs/intent/memory/runtime/runtime-design.md

### EARS
- docs/intent/memory/runtime/runtime-specs.md (34 specs, prefix `MEM-RT`: 34 `[x]`, 0 `[ ]`, 0 `[D]`)

### Cross-segment
- docs/intent/settings-store/settings-store-specs.md (STORE-DLV-004: the one-shots wait for the memory unit's credentials message; cited with MEM-RT-START-007 in services/memory/src/oneshot.ts)

### Tests
`@spec MEM-RT-` annotations are in:
- packages/bus/test/resilience.test.ts
- services/memory/test/backend.test.ts
- services/memory/test/fake-store.test.ts
- services/memory/test/health.test.ts
- services/memory/test/main.test.ts
- services/memory/test/memory.test.ts
- services/memory/test/notes-store.pg.test.ts
- services/memory/test/oneshot-config.test.ts
- services/memory/test/reembed.test.ts
- services/memory/test/region.test.ts
- services/memory/test/startup.test.ts
- services/memory/test/store-contract.ts

### Code
`@spec MEM-RT-` annotations are in:
- services/memory/src/backend.ts
- services/memory/src/consolidate.ts
- services/memory/src/fake-store.ts
- services/memory/src/health.ts
- services/memory/src/main.ts
- services/memory/src/oneshot.ts
- services/memory/src/reembed-run.ts
- services/memory/src/reembed.ts
- services/memory/src/reflect.ts
- services/memory/src/region.ts
- services/memory/src/startup.ts
- services/memory/src/store.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Event handling | MEM-RT-EVT-001 to MEM-RT-EVT-002 | 2 | 0 | 0 |
| Stores and schema | MEM-RT-STORE-001 to MEM-RT-STORE-004 | 4 | 0 | 0 |
| Backend selection | MEM-RT-BACKEND-001 to MEM-RT-BACKEND-006 | 6 | 0 | 0 |
| Re-embedding | MEM-RT-REEMBED-001 to MEM-RT-REEMBED-006 | 6 | 0 | 0 |
| Startup and shutdown | MEM-RT-START-001 to MEM-RT-START-007 | 7 | 0 | 0 |
| Health | MEM-RT-HEALTH-001 to MEM-RT-HEALTH-009 | 9 | 0 | 0 |

**Summary:** 34 specs: 34 implemented, 0 deferred, 0 gaps.

## Work Required

### Must Fix
None.

### Nice to Have
None.
