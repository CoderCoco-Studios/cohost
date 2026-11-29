# Arrow: cortex/context

What a reply is built from: memory recall, the familiarity line and the viewer notes from memory, the prompt and the parsing of the reply, the fallback acknowledgement, and forgetting removed chat. A leaf of the [cortex](../../intent/cortex/cortex-design.md) sub-HLD.

## Status

**MAPPED.** 52 specs: 52 implemented, 0 gaps, 0 deferred.

Orientation:

- Design: [context-design.md](../../intent/cortex/context/context-design.md); where recall, notes and the prompt sit in the think pipeline is the [cortex](../../intent/cortex/cortex-design.md) sub-HLD's.
- Cross-segment edges: memory answers recall and notes and sends `memory.viewer`; working-memory renders the transcript and keeps the fallback and heard marks; shared-runtime's untrusted-text guard quotes and bounds viewer text; model-backends' stop list is pinned against working-memory's tags.

## Spoken fallback line

Design: LLD Fallback acknowledgement. The transcript marks a line replaced by a fallback; the next reply gets a hint stating the base chance (`brain.cortex.fallback_ack_chance`, 0.25) and the model decides in character; nothing enforces the rate, so it drifts. `CTX-THINK-EVT-008`, `CTX-CTXT-FALL-001` to `007`. `voice.failed` is subscribed in `startup.ts`; `cortex.ts` keeps the pending glitch and consumes it when the reply that carried its hint is published; `prompt.ts` renders the one `## Now` line (`glitchLine`). What a failed sink of a streamed line records is the [line](line.md) leaf's (CTX-LINE-FALL-008, 009, 011, 012).

## Viewer notes

Design: LLD Viewer notes and Forgetting removed chat. `CTX-CTXT-VIEWER-001` to `004` (familiarity line from memory's `regular` flag, keyed by `viewerKey`; a `memory.viewer` without `platform` makes no note) and `CTX-CTXT-NOTES-001` to `012` (`notesViewers` and `fetchNotes` in `cortex.ts`, requested in parallel with recall under one deadline; `matchNotes` matches reply entries by platform and user id, else by name; `peopleBlock` in `prompt.ts`). `CTX-CTXT-FORGET-001` to `003`: `chat.removed` calls `ctx.forget` and, for `scope: user`, deletes that viewer's familiarity note; the think in flight is not aborted and builds its prompt, after the recall and notes replies, from the window and notes as they then stand.

## Decisions applied

Owner decisions of 2026-11-01 on the audit questions that fall in this leaf (the others are in [think](think.md) and [checks](checks.md)):

1. **B21** Raw model reply → logged at `debug`; timing and counts stay at `info`. `CTX-CTXT-PROMPT-007`.
2. **B9** Viewer note → deleted only after the reply's `brain.say` is published. `CTX-CTXT-VIEWER-003`.
3. **S30** Empty focus text → recall falls back to the vision summary. `CTX-CTXT-RECALL-001`.
4. **P10** Tag/stop contract → working-memory owns the tags; a cortex-level test pins tags against the provider's stops. `CTX-CTXT-PROMPT-008`.

## Key Findings

1. **Viewer notes are consumed after the say** — `readReply` calls its `onSaid` once the first clause's `brain.say` is out; a newer note is never deleted by an older reply.
2. **Raw LLM text is `debug` only**, logged once per think in `readReply`'s `finally`; the `llm reply` info line is logged only when the reply was not stopped (`cortex.ts`).
3. **Tag/stop contract is pinned** — `transcript-stops.test.ts` captures the stop list the Ollama and OpenAI-compatible providers send (`TRANSCRIPT_STOPS` is not exported) and checks it against `TRANSCRIPT_TAGS` and the rendered transcript.

## Architecture

**Key Components:**
1. `prompt.ts` — `buildMessages` (system and user prompt, the `## People here` block, the glitch line, the tool notice) and `parseReply` (emotion and gesture tags).
2. `cortex.ts` — the recall and notes requests (`fetchNotes`, `notesViewers`, `matchNotes`), the familiarity notes, the pending glitch, `chat.removed`.

## References

### HLD
- docs/high-level-design.md (Segments table, brain: cortex)

### LLD
- docs/intent/cortex/cortex-design.md (sub-HLD)
- docs/intent/cortex/context/context-design.md

### EARS
- docs/intent/cortex/context/context-specs.md (52 specs, prefix `CTX-CTXT`: 52 `[x]`, 0 `[ ]`, 0 `[D]`)

### Tests
`@spec CTX-CTXT-` annotations are in:
- services/cortex/test/cortex.dispositions.test.ts
- services/cortex/test/cortex.region.test.ts
- services/cortex/test/cortex.release.test.ts
- services/cortex/test/cortex.stream.test.ts
- services/cortex/test/cortex.test.ts
- services/cortex/test/fallback.test.ts
- services/cortex/test/mock.test.ts
- services/cortex/test/prompt.test.ts
- services/cortex/test/startup.test.ts
- services/cortex/test/tools.test.ts
- services/cortex/test/transcript-stops.test.ts

### Code
`@spec CTX-CTXT-` annotations are in:
- services/cortex/src/cortex.ts
- services/cortex/src/prompt.ts
- services/cortex/src/startup.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Memory recall | CTX-CTXT-RECALL-001 to CTX-CTXT-RECALL-005 | 5 | 0 | 0 |
| Viewer notes | CTX-CTXT-VIEWER-001 to CTX-CTXT-VIEWER-004 | 4 | 0 | 0 |
| Viewer notes from memory | CTX-CTXT-NOTES-001 to CTX-CTXT-NOTES-012 | 12 | 0 | 0 |
| Prompt and reply | CTX-CTXT-PROMPT-001 to CTX-CTXT-PROMPT-020 | 20 | 0 | 0 |
| Fallback acknowledgement | CTX-CTXT-FALL-001 to CTX-CTXT-FALL-007, CTX-CTXT-FALL-010 | 8 | 0 | 0 |
| Forgetting | CTX-CTXT-FORGET-001 to CTX-CTXT-FORGET-003 | 3 | 0 | 0 |

**Summary:** 52 specs: 52 implemented, 0 deferred, 0 gaps.
