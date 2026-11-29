---
parent: cortex
prefix: CTX-CHECK
---

# cortex/checks

Describes the intended design of the cortex's checks leaf and the code that realizes it. Each row in Decisions & Alternatives cites the evidence for its rationale, or gives the engineering reason the design rests on where no recorded source exists. Specs: [checks-specs.md](checks-specs.md). Parent: the [cortex](../cortex-design.md) sub-HLD, which holds the think pipeline every leaf plugs into and the principles the leaves share; see the [high-level design](../../../high-level-design.md).

## Context and Design Philosophy

The checks leaf holds the two judgements a reply passes before it is spoken. The `cortex.critic` hook is the owner's choice of inhibition: the default `rules` critic passes everything, and an `llm` or `http` critic may veto or rewrite the whole reply. The repetition check is built in and deterministic: it runs no model and does no I/O, so it holds with every critic kind and cannot fail. Neither may block speech by failing: a critic that errs or times out falls back to passing the line. Where the checks sit in the order of a clause (critic, repetition check, then the mute and busy re-check) is the [cortex](../cortex-design.md#the-think-pipeline) sub-HLD's; how a critic's kind changes when clauses are published is the [line](../line/line-design.md#streaming-the-reply) leaf's.

## Critic

Built by `critic.ts`.

`createCritic` wraps `Module("cortex.critic", cfg.brain.cortex.critic, ...)`
(`critic.ts`) from `@cohost/modules`. Kinds: `rules` (default, always
`{ok:true}`: it inspects nothing, so the default critic checks neither content nor repetition), `llm` (an "inner editor" system prompt, JSON reply, 160 tokens,
`critic.ts`) and `http` (POST the `CriticInput`, whose `transcript` is the rendered transcript with its `«` and `»` marks and no notice; CTX-CHECK-CRITIC-013). The `llm` critic reads the same marked transcript as the reply, so its system turn carries `untrustedNotice` too: a quoted viewer line that tells the editor to approve something is data. Its rule against repeating "something said moments ago" has the co-host's own last lines in front of it whatever the chat volume (working-memory, Keeping the co-host's own lines in the window); it is a semantic judgement by a model that can fail or be absent, which is why the built-in repetition check below exists beside it and not in its place. A returned `text` is parsed like a model reply ([Streaming the reply](../line/line-design.md#streaming-the-reply), [Checks by critic type](../line/line-design.md#streaming-the-reply); CTX-CHECK-CRITIC-007 to CTX-CHECK-CRITIC-011). The `llm` and `http` kinds see the whole reply, which is why a reply is collected before any clause is published when one of them is configured; the `rules` kind sees nothing and lets each clause go as it arrives. The llm critic applies the
reply prompt's length rule, one short spoken line (`CTX-CHECK-CRITIC-006`,
`critic.ts`). `validate` requires boolean
`ok`, trims `text` and drops blank text, drops unknown `emotion`, keeps `note` only
if a string (`critic.ts`). Anything unusable, a thrown error or a timeout falls
back to the rules result (pass-through) inside `Module.run`
(`packages/modules/src/index.ts`), so the critic can never block speech by
failing at run time. A critic configuration the `Module` constructor rejects (for
example `kind: http` with an empty `url`, `packages/modules/src/index.ts`)
throws while `cortexMain` builds the critic, inside the bootstrap's handler, so it
takes the `fatal` path and exits 1 (`CTX-THINK-START-005`).

## Repetition check

The co-host should not say the same thing twice in a row, and chat must not be able to make it: a model given a flood of near-identical messages tends to answer them with near-identical lines. The built-in check is deterministic, runs no model and does no I/O, and is part of cortex rather than of the critic hook, so it holds with every critic kind, the default `rules` critic included. Having no model it has no fallback of its own (HLD tenet 3). Specified by CTX-CHECK-REPEAT-001 to CTX-CHECK-REPEAT-015.

- **What it compares.** The reply about to be said (after the critic, so a rewrite is checked too) against every `self` entry the working-memory window holds, whatever its source: cortex replies, reflex lines and operator lines, except the entry of the line being streamed, which is the reply itself. It never compares against chat. For a streamed reply the text compared is the reply so far, every clause up to and including the one about to be published, and the check runs before each clause, so a reply that begins to repeat a recent line is cut at the clause where the overlap reaches the threshold. A reply collected for an `llm` or `http` critic is compared once, whole.
- **What each recent line is taken to be.** What was heard: the entry's `heard` text when it has one, else its `fallback` text when a fallback line played in its place, else its text as the co-host meant it. The `heard` record is the spoken part of an interrupted line (an interrupted `voice.done` carries `spokenText` when mouth can compute it) or the empty string when nobody heard the line (a `voice.failed` without a fallback, until a non-interrupted `voice.done` for the same id clears it; for a streamed line the clauses before the failed one); a line with an empty `heard` is not compared. An interrupted line whose `spokenText` is absent is compared as meant. A line for which cortex has no playback event (one voice dropped before it started publishes none) is compared as meant: the check cannot tell it was never heard, and errs towards holding a reply back (CTX-CHECK-REPEAT-003).
- **Similarity.** A word is a maximal run of characters in the Unicode categories L, M and N in the lower-cased text (`toLowerCase()` with no locale argument), with apostrophes (U+0027 and U+2019) removed inside a word first, so `don't` is `dont`. A line's word set is its distinct words. Two empty word sets are never a repeat. When either word set has fewer than three words, the lines are a repeat only if their word sets are equal and non-empty. Otherwise the similarity is the size of the intersection of the two word sets divided by the size of their union (Jaccard), and the lines are a repeat when it is at least `brain.cortex.repeat_similarity`. The value 0 turns the check off. Config owns the key, its default and its range.
- **On a hit.** On the first clause cortex stays silent: it ends the think without a line ([No-line exit](../cortex-design.md#the-no-line-exit-and-the-single-status-rule)), logs the similarity and which recent line matched (the texts only at `debug`, as for the raw reply) and publishes no `brain.say`. On a later clause the reply ends there: the clause is not published, the closing event is empty with `cut` `repeat`, and what was already said stays said. It does not retry with another prompt: a veto does not retry either, and a retry would add a model call and its latency to a line that is already late. When nothing was published the viewer note and a pending glitch are kept for the next think, as for a veto, because they are consumed only by a published reply. Salience has already marked the focus seen, so the same events do not trigger another think.
- **Lines that are not from a think.** The check never withholds one: a salience reflex, an operator `say` (an explicit override that bypasses every gate) and the spoken fallback line are not cortex replies, so the check does not run on them. They are `self` entries in the window, so they are in the comparison set a later reply is checked against.
- **No window, no hit.** With no `self` entry in the window the check does nothing.

The check is count-based like the window: the lines in the window are compared however old they are. A co-host that spoke once an hour ago and speaks again compares against that hour-old line; on a quiet stream a genuine repeat after a long gap is therefore also held back. Which lines the window still holds is working-memory's rule: the newest few `self` entries survive a flood of chat, older ones until the window evicts them.

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|----------|--------|------------------------|-----------|
| Reply length | one short spoken line in both the prompt and the llm critic | critic allows two sentences | owner decision 2026-11-01: the critic enforces the prompt's rule; `CTX-CHECK-CRITIC-006` |
| Where the repetition check runs | Inside cortex, after the critic and before the mute and busy re-check, on the reply so far before each clause (the whole reply once for a collected one); a hit is silence by the [No-line exit](../cortex-design.md#the-no-line-exit-and-the-single-status-rule) on the first clause and a cut on a later one; reflex, operator and fallback lines are exempt | Inside the critic's `rules` implementation; before the critic; before and after it; on the first clause only; on each clause alone; retry the think with a "say something different" hint; only the `llm` critic's repetition rule | A rules critic that checked repetition would not run when the owner configures an `http` or `llm` critic, and the check must hold with every kind. After the critic is the one position that also covers a rewritten line; the check is cheap, so the only cost is the critic call on a line that is then dropped, paid only by an `llm` or `http` critic. Checking the cumulative text catches a reply that starts differently and then repeats a recent line, which a first-clause check would miss and a per-clause check would score as short lines; the line's own entry is excluded because it is the reply. A retry is a second model call on a line that is already late, and a veto does not retry ([One thought at a time](../cortex-design.md#context-and-design-philosophy)). Reflexes and operator lines never pass through `think`, and an operator `say` is an override. |
| Critic rewrite is parsed | A critic's `text` goes through `parseReply` like a model reply; its `emotion` wins when valid; a tag in the text does not | Trust the rewrite as returned | An `http` or `llm` critic is a model or an owner's service and can return several lines, brackets or delimiters; whatever reaches `brain.say` must meet the same single-line rule. |
| Similarity measure | Jaccard of word sets (characters of categories L, M and N, lower-cased, apostrophes removed), with an exact-set rule when either line has under three words; threshold `brain.cortex.repeat_similarity`, 0 off | Exact match only; character n-gram overlap; edit distance; embedding similarity; Jaccard alone | Exact match misses "Nice shot!" then "nice shot!!"; edit distance and n-grams score long lines inconsistently and are hard to explain to the owner who tunes the key; an embedding needs a model call, against a check meant to need none. Jaccard alone would call "Nice shot" and "Nice play" half similar and "ok" and "ok then" half similar, so for short lines only equality counts, and two empty sets (a line of emoji or punctuation) never count. A reworded repeat with different words is not caught, which the `llm` critic's judgement can still catch. |
| Compared lines | Every `self` entry in the window, by what was heard | Only the protected own lines; a separate longer history; a time limit | The same lines the model sees, so the check and the prompt cannot disagree, with no second record. Comparing only the protected few would let a line repeat the moment it left them while it was still on screen. A time limit needs a clock the window does not use (WM-WIN-002); the cost is that a quiet stream holds back a repeat after a long gap. |
| What was heard | `heard`, else `fallback`, else the meant text; an empty `heard` skips the line; a dropped line cannot be observed and is compared as meant | Always the meant text; compare nothing that did not play | Repeating what the audience heard is what a viewer notices. Cortex sees no event for a line voice dropped unstarted, so it cannot exclude it; comparing it is the conservative error (a held-back reply rather than a spoken repeat). |
| Critic as a `Module` hook | `rules` / `llm` / `http` with rules fallback | built-in moderation only | Commit `969f6d7`: regions "expose their judgement as a Module"; "cortex.critic: inhibition; can veto or rewrite a reply before it's spoken"; "Any failure falls back to rules". `critic.ts` |
| `rules` critic hook on the first clause only | The hook is asked once per reply; later clauses do not call it | Ask per clause; do not ask | The rules critic's answer is fixed, so a call per clause costs nothing useful, and the one call gives every reply the `criticEndedAt` stamp. |

## Open Questions & Future Decisions

- **A reply left unspoken by a hit.** A repeat that stays silent also leaves a mentioned viewer unanswered, as a critic veto does. Readings: leave it (a retry adds a model call to a late line); or retry once with a hint when the focus is a mention. Not decided.

## References

Files in leaf:
- `services/cortex/src/{critic,repeat}.ts`
- Tests: `services/cortex/test/{critic,repeat}.test.ts`

Other segments (direction):
- region-hooks: `Module` for `cortex.critic`, `hookHealth`, `pingHooks`.
- model-backends: the chat provider an `llm` critic calls.
- working-memory: the `self` entries and their `heard` and `fallback` records the repetition check compares against; the rendered transcript the critic reads.
- config: `brain.cortex.{critic.*, repeat_similarity}`.
