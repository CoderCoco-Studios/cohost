---
title: When it talks
description: Control how often the co-host speaks up, when it stays quiet, when it chimes in unprompted, and how to give it instant canned reactions.
track: simple
verified: a86e930
---

# When the co-host talks

The co-host does not answer every chat message. A part called [salience](../../start/glossary.md#salience) scores what is going on and decides whether it is worth speaking. This page shows the dials that change that decision, and the [reflexes](../../start/glossary.md#reflex) that skip the decision entirely.

## What you need

- A running co-host. Start with [Try it with no accounts](../install/first-run.md) if you have not yet.
- A text editor, or the dashboard's **Settings** screen. The [dashboard tour](../operate/dashboard.md) shows the screen.

## How it decides

Salience gives each new thing a score. The bigger the score, the more it wants to answer.

| What happened | Score |
| --- | --- |
| Someone said the co-host's name | 1.0 |
| Someone spoke in voice | 0.9 |
| A chat message with a question mark | 0.55 |
| A message from a moderator or subscriber | 0.35 |
| The screen changed | 0.3 |
| Plain chat | 0.15 |

The scores add up as unanswered things pile up. The co-host speaks when the total reaches `speak_threshold` (0.6). So a mention of its name always gets a reply, but a lone "lol" never does, and a few plain chat lines in a row eventually might.

Even then it stays polite:

- It never speaks within `cooldown_ms` (6000, so six seconds) of its last line.
- It never talks while it is still thinking or while its voice is still playing.
- After `idle_chatter_ms` (90000, a minute and a half) of quiet it may pipe up on its own, but only if something new has happened that it has not reacted to. A completely silent stream stays silent.
- An excited [mood](mood.md) lowers the threshold by up to `arousal_bias` (0.2), so a buzzing co-host is chattier.

Salience decides the moment a finished line of speech arrives (`trigger_on_speech` is on by default) and otherwise checks every `tick_ms` (1500).

With early reply on (`ears.early.enabled`) and `trigger_on_speech` on, salience also looks at a sentence while it is still being spoken. If the early transcript, with whatever else is new, would earn a reply, the reply is prepared but not spoken until the matching final confirms it. The co-host may start thinking before the sentence ends. It is prepared only when the early speech itself is what it would answer; if an unseen chat mention would win, nothing is prepared and the final is answered as it would be without early reply. If the sentence changes or the streamer resumes, the prepared reply is withdrawn. A prepared reply waits at most `unresolved_limit_ms` (4000) before it is dropped, so a stalled one clears on its own. Mute, pause and `forget_context` withdraw it at once. Early transcripts are never added to the context, and an early transcript that a reflex answers is left to the final.

## Change the dials

All of these live under `brain.salience`, in the **Salience** section of the dashboard's **Settings** screen: change a value, press **Check**, then **Save**. From a terminal, `mise run config:set -- brain.salience.speak_threshold 0.8` sets one (see [Changing a setting](../operate/settings.md#changing-a-setting)). Settings apply when the services that read them restart, and after a save the page offers to restart them.

| You want | Change |
| --- | --- |
| A quieter co-host | Raise `speak_threshold` (try 0.8) or `cooldown_ms`. |
| A chattier co-host | Lower `speak_threshold` (try 0.4) or `idle_chatter_ms`. |
| No unprompted chatter | Set `idle_chatter_ms` very high, such as 3600000 (an hour). |
| No automatic reply to its name | Set `reply_on_mention` to `false`. |

::: aside
Silence is a feature. The best co-hosts know when you are mid-clutch and say nothing. I am working on it. Mostly.
:::

Every key is listed in the [configuration reference](../../advanced/reference/config.md).

## Interrupting

With `barge_in: true` (off by default, because it has not been tried live yet), someone speaking over the co-host stops its voice mid-line and the co-host answers the interrupter. Only speech from the sources in `barge_in_sources` (by default `discord`) counts, and only lines of at least `barge_in_min_words` words (default 2), so "mm-hm" does not cut it off. Lines a reflex said are never interrupted.

A source that can hear the co-host's own voice, such as a capture of your desktop sound, would otherwise make the co-host answer itself. That source is deaf while a line plays and for `ears.echo_tail_ms` afterwards (1500). `ears.echo_suppress_sources` lists those sources (default `desktop`). Discord already filters the bot's own audio.

## Interjecting

With `interject: true` (off by default, because it has not been tried live yet), the co-host may answer a sentence while the speaker is still talking, instead of waiting for them to finish. This happens only when the early reply is already being prepared (`ears.early.enabled` and `trigger_on_speech` both on) and the speaker pauses and then carries on. The co-host then starts its prepared answer, and the sentence goes into the window as an unfinished line before it.

It is a chance, not a rule. Each time it is eligible, the co-host draws once and asks only when the draw is below `interject_chance` (0.15). It asks only when the early sentence has at least `interject_min_words` (4) words, and at least `interject_min_gap_ms` (120000, two minutes) has passed since the last interjection it actually spoke. If the co-host does not speak the answer, no gap is charged.

When the speaker finishes, what happens depends on the rest of the sentence:

- A short continuation of fewer than `interject_followup_min_words` (3) words is ignored. The co-host does not answer it.
- With `interject_yield: true` (the default), a longer continuation stops the interjected line if it is still playing, and the co-host then answers the whole sentence. The yield applies whether or not `barge_in` is on.
- With `interject_yield: false`, the line is not stopped for the continuation. It talks over the speaker for the length of the line, unless `barge_in` is on and its conditions hold.

| You want | Change |
| --- | --- |
| Interjections rare | Lower `interject_chance` (try 0.05), or raise `interject_min_gap_ms`. |
| No interjections at all | Leave `interject` off, or set `interject_chance` to 0. |
| The co-host to let the speaker finish | Keep `interject_yield` on. |
| The co-host to talk over the speaker for its full line | Set `interject_yield` to `false`. This is the one case where the co-host does not give way to someone who speaks over it. |

## Reflexes

A reflex is a reaction that skips the thinking. You give it a pattern to look for and some lines to say. When an [event](../../start/glossary.md#event) matches, the co-host says one of the lines instantly, with no language model in the loop. That suits things that should get a reaction before anyone has time to think: a death on screen, a raid.

Each rule is an entry in `brain.salience.reflexes`:

```yaml
brain:
  salience:
    reflexes:
      - match: "\\b(you died|game over|wasted)\\b"
        on: [vision]
        say: ["Oof.", "Welp.", "That one hurt."]
        emotion: surprised
        cooldown_ms: 45000
      - match: "\\braid\\b"
        on: [chat]
        say: ["Oh hey, welcome in everyone!"]
        emotion: happy
        cooldown_ms: 120000
```

| Key | Meaning |
| --- | --- |
| `match` | A case-insensitive pattern (a regular expression). Backslashes are doubled in YAML. |
| `on` | Which senses to look at: `chat`, `speech` or `vision`. |
| `say` | Lines to choose from at random. |
| `emotion` | The face to wear while saying it. |
| `cooldown_ms` | How long this rule waits before it can fire again. Each rule has its own. |

The `vision` sense needs the screenshot sense running; the [OBS page](../connect/obs.md) sets it up. Without it, only chat and speech can trigger a reflex.

## How you know it worked

- Send a chat line that mentions the co-host's name using **Pretend to be a viewer** in the dashboard's Nerves lab. It should answer within a few seconds.
- For a reflex, send a line that matches. The co-host answers with one of your lines at once.
- The [bus](../../start/glossary.md#bus) **Activity** feed in the dashboard's Attention lab shows an `attention.focus` event each time salience decides to speak.

## If it didn't

- Nothing happens at all: check that `salience` is `up` on the [service health page](../operate/health.md).
- A change did not apply: settings apply when the service restarts. See [Starting and stopping](../operate/start-stop.md).
- A reflex never fires: the pattern probably has a typo or the wrong `on` sense. See [Troubleshooting](../troubleshooting.md).
