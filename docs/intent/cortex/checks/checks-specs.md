# cortex/checks specs

Prefix `CTX-CHECK`. Design: [checks-design.md](checks-design.md). These specs cover the checks a reply passes before it is spoken: the `cortex.critic` hook and the built-in repetition check. `[x]` = implemented, `[ ]` = intended but not yet implemented (gap), `[D]` = deferred. Test paths are relative to the repo root; a `<!-- test: -->` pointer names the test that carries the matching `@spec` annotation; `<!-- openspec: -->` names the retired OpenSpec requirement the line descends from (the LID line wins where they differ).

## Critic

- [x] **CTX-CHECK-CRITIC-001**: When the reply, or with the `rules` critic its first clause, has two or more characters, the cortex shall pass `{text, emotion, reason, transcript}` through the `cortex.critic` module configured by `brain.cortex.critic`. <!-- openspec: cortex § Critic inhibition --> <!-- test: services/cortex/test/cortex.region.test.ts -->
- [x] **CTX-CHECK-CRITIC-002**: When the critic returns `ok: false`, the cortex shall log the note, publish no `brain.say` and end the think without a line (CTX-THINK-GATE-012). <!-- openspec: cortex § Critic inhibition (Veto) --> <!-- test: services/cortex/test/cortex.region.test.ts --> <!-- exit status: CTX-THINK-GATE-012, built in #196 -->
- [x] **CTX-CHECK-CRITIC-003**: When the critic returns a valid `emotion`, the cortex shall use it as the line's emotion, and when it returns `text` the cortex shall speak the parsed replacement (CTX-CHECK-CRITIC-007). <!-- openspec: cortex § Critic inhibition (Rewrite) --> <!-- test: services/cortex/test/cortex.region.test.ts -->
- [x] **CTX-CHECK-CRITIC-004**: Where the critic kind is `rules`, the cortex shall pass every line through unchanged. <!-- openspec: cortex § Critic inhibition --> <!-- test: services/cortex/test/critic.test.ts -->
- [x] **CTX-CHECK-CRITIC-005**: When an `llm` or `http` critic output is unusable (no boolean `ok`), the cortex shall fall back to pass-through (as it shall when the critic throws or times out), and from a usable output shall trim `text`, drop a blank `text` or an unknown `emotion`, and keep `note` only when it is a string. <!-- openspec: cortex § Critic inhibition --> <!-- code: critic.ts:16-24 --> <!-- test: services/cortex/test/critic.test.ts, services/cortex/test/critic.test.ts, services/cortex/test/critic.test.ts -->
- [x] **CTX-CHECK-CRITIC-006**: Where the critic kind is `llm`, the cortex shall ask the model, as the co-host's inner editor and within 160 tokens, to block a line that is hateful, doxxes anyone, breaks character, narrates instead of speaking, repeats something said moments ago or is longer than one short spoken line (the length rule of the reply prompt, `CTX-CTXT-PROMPT-001`), to return a fixed line when a small edit fixes it, and to answer with JSON only. <!-- test: services/cortex/test/critic.test.ts -->
- [x] **CTX-CHECK-CRITIC-007**: When the critic returns `text`, the cortex shall parse it with the reply parser used for the model's reply (first line only, bracketed text and the delimiters `«` and `»` stripped) and use the parsed text as the line.
- [x] **CTX-CHECK-CRITIC-008**: If the parsed critic replacement is shorter than two characters, then the cortex shall publish no `brain.say` and end the think without a line (CTX-THINK-GATE-012). <!-- exit status: CTX-THINK-GATE-012, built in #196 -->
- [x] **CTX-CHECK-CRITIC-009**: When the critic returns `text`, the cortex shall ignore an emotion tag inside that text and take the emotion from the critic's `emotion` when it is valid and otherwise from the model's reply.
- [x] **CTX-CHECK-CRITIC-010**: Where the critic kind is `llm`, the cortex shall carry the `@cohost/shared/untrusted` `untrustedNotice` with the subject `what a viewer typed in chat` in the critic's system prompt.
- [x] **CTX-CHECK-CRITIC-011**: When the cortex builds the `llm` critic prompt, it shall use the `transcript` of the critic input as it is, and shall not quote it again.
- [x] **CTX-CHECK-CRITIC-012**: When the critic returns `text`, the cortex shall keep the gesture of the model's original reply, and shall strip a `[gesture:...]` inside the critic's text like any other bracketed span.
- [x] **CTX-CHECK-CRITIC-013**: Where the critic kind is `http`, the cortex shall send the `transcript` as `Context.transcript` rendered it, with its `«` and `»` marks, and no notice.

## Repetition check (REPEAT)

- [x] **CTX-CHECK-REPEAT-001**: When a think has a clause about to be published after the critic, the cortex shall run the repetition check on the reply so far, every clause up to and including that one, before the mute and busy re-check; with an `llm` or `http` critic it shall run the check once, on the whole reply, before any clause is published.
- [x] **CTX-CHECK-REPEAT-002**: When the cortex runs the repetition check, it shall compare the text against every `self` event in its working-memory window, whatever the source of that line, except the event of the line being streamed.
- [x] **CTX-CHECK-REPEAT-003**: When the cortex takes the text of a recent line for the repetition check, it shall use the event's `heard` text when it has one, else its `fallback` text, else its text.
- [x] **CTX-CHECK-REPEAT-004**: When a recent line's `heard` text is the empty string, the cortex shall leave that line out of the repetition check.
- [x] **CTX-CHECK-REPEAT-005**: When the cortex computes the word set of a line for the repetition check, it shall lower-case the line with `toLowerCase()` and no locale argument, remove apostrophes (U+0027 and U+2019) inside words, and take as words the maximal runs of characters in the Unicode categories L, M and N, each distinct word once.
- [x] **CTX-CHECK-REPEAT-006**: If both lines of a comparison have an empty word set, then the cortex shall not count them as a repeat.
- [x] **CTX-CHECK-REPEAT-007**: If either line of a comparison has fewer than three words, then the cortex shall count the two lines as a repeat only if their word sets are equal and non-empty.
- [x] **CTX-CHECK-REPEAT-008**: When both lines of a comparison have at least three words, the cortex shall count them as a repeat if the size of the intersection of the two word sets divided by the size of their union is at least `brain.cortex.repeat_similarity`.
- [x] **CTX-CHECK-REPEAT-009**: Where `brain.cortex.repeat_similarity` is 0, the cortex shall not run the repetition check.
- [x] **CTX-CHECK-REPEAT-010**: When the repetition check finds a repeat on the first clause, the cortex shall publish no `brain.say`, end the think without a line (CTX-THINK-GATE-012) and log the similarity and the matching line.
- [x] **CTX-CHECK-REPEAT-011**: When the repetition check finds a repeat on the first clause, the cortex shall keep the viewer note and the pending glitch for the next think.
- [x] **CTX-CHECK-REPEAT-012**: When the repetition check finds a repeat, the cortex shall make no further LLM request for that focus.
- [x] **CTX-CHECK-REPEAT-013**: The repetition check shall not withhold a line that did not come from a think: a salience reflex line, an operator `say` line or a spoken fallback line.
- [x] **CTX-CHECK-REPEAT-014**: If the working-memory window holds no `self` event, then the repetition check shall find no repeat.
- [x] **CTX-CHECK-REPEAT-015**: The repetition check shall use no model and perform no I/O.
