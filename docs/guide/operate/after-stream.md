---
title: After a stream
description: Wrap up a stream the tidy way, with a reflection pass that lets the co-host learn from the show and an optional consolidation pass over its viewer notes.
track: simple
verified: a86e930
---

# After a stream

When the stream ends you do not have to do anything but press Stop. Two optional jobs make the next stream better: the **reflection pass**, where the co-host writes down what it learned, and the **consolidation pass**, which tidies its notes about viewers. This page shows both, and when to skip them.

## What you need

- A co-host that ran for a while with real [memory](../tune/memory.md). In [mock mode](../../start/glossary.md#mock-mode) the memory is not kept, so the passes have nothing to work on.
- The `memory` service stopped for the reflection pass, or the whole stack: both passes run as one-shot jobs beside it. A [Stop](start-stop.md) comes before the consolidation pass.

## The reflection pass

Reflection lets the co-host update its own [personality](../tune/personality.md). It reads what was said since the last reflection (up to 600 memories, oldest first), asks the [language model](../../start/glossary.md#llm) for three to six short bullet points about what it learned, and adds them under a dated heading in the personality's `## Learned` section.

Run it from the dashboard's **Services** screen: stop the `memory` service (**Stop** on its row; the button waits with **Stop the memory service first** until you do), then press **Run reflection pass** under **Memory maintenance** in the **Stack** card and confirm. The Persona lab's **Reflection** section has the same button. It can take up to 30 minutes.

It runs once as a one-shot [container](../../start/glossary.md#container) of the memory service, with the memory service's settings and credentials, and reaches the database and models the stack's containers run. The pass does not write the personality itself: it leaves its new text in an outbox, and the dashboard stores it in the [settings store](settings.md#where-your-settings-live) when the pass ends well, or at its next start if the pass was cut short. If you edited the personality between the pass reading it and the outbox being stored, your edit wins: the bullets are not stored, and a warning says so.

The pass is careful about when to do nothing:

- With fewer than 5 new memories it does nothing and tries again next time with the new ones included.
- If the model's answer holds no bullet points, it does nothing and reports so.
- If another memory job is running, it does nothing and leaves your place marked for next time.
- With the in-memory store used by mock mode it does nothing, because the memories are already gone.

When it works, it adds the bullets. Read them in the personality editor on the dashboard's **Settings** screen (**Personality**, the first entry under Identity). **Edit or delete anything you do not like** in that editor. It is only text, and what is left is what the co-host acts on next time. The [cortex](../../start/glossary.md#cortex) reads the new text at its next start, or at once when you save in the dashboard's editor.

::: aside
I write notes to myself after every show. Last week's said "Chris, stop dying to the same door." You can delete that. It will be true again.
:::

Reflection uses the same model as the [cortex](../../start/glossary.md#cortex), so it counts toward a hosted model's bill; see [Choose a model](../tune/model.md).

## The consolidation pass

While the co-host runs, it jots short notes about viewers and lets them fade. The consolidation pass tidies them: it merges duplicates, fixes wording, rechecks whether a note is sensitive, promotes notes that kept coming up and drops ones that faded away.

It is optional. The memory service starts one on its own when 20 notes are waiting (the `dirty_threshold`) and the co-host is idle, and it catches up at its next start anyway, so skipping it loses nothing.

Run it after Stop: on the dashboard's **Services** screen, press **Run consolidation pass** (it appears after a successful Stop) and confirm.

It runs the stack's one-shot `consolidate` [container](../../start/glossary.md#container) with [Docker](../../start/glossary.md#docker), handing it its settings and credentials as a Launch does. It starts the database and [Ollama](../../start/glossary.md#ollama) if they are down and leaves them running. It can take up to half an hour when there is a lot to tidy.

## Look at what it learned

Two places show what the co-host kept:

- The **Viewers** screen on the dashboard lists each viewer's notes. Delete or correct any you disagree with. See [Memory and viewer notes](../tune/memory.md). When a platform removes a chat line, the co-host deletes its stored copy from memory; notes already made from that line stay, and you can delete them here.
- The `## Learned` section of the personality holds the bullets from reflection. See [Personality](../tune/personality.md).

## How you know it worked

- The **Stack** card says `Reflection finished`, and the personality (**Settings**, **Personality**) has a new dated block under `## Learned`.
- The **Stack** card says `Consolidation finished`.

## If it didn't

- Reflection says it did nothing: that is usually the rule about fewer than 5 new memories. Run a longer stream first.
- The card says `Reflection failed` or `Consolidation failed` with a reason: read it. A pass that cannot reach the database usually means [Docker](../../start/glossary.md#docker) is not running. See [Starting and stopping](start-stop.md).
- Anything else: [Troubleshooting](../troubleshooting.md).
