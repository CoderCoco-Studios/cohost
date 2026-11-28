---
title: Discord
description: Create and invite the one Discord bot, start the discord, ears and mouth services, and choose the voice channel the co-host hears and speaks in.
track: simple
verified: a86e930
---

# Discord

By the end of this page the co-host will sit in a Discord voice channel of your choice, hear what is said there, and speak its replies into it. It uses exactly one Discord bot for both jobs.

::: aside
One bot. One seat. I do not need a second account to talk over myself. I can manage that for free.
:::

## What you need

- A [real install](../install/real-install.md) with the dashboard running.
- A Discord server where you can add a bot, and a voice channel in it.
- A free Discord developer application at `https://discord.com/developers`.

## How the pieces fit

Three separate, optional services cooperate: the Discord connector, ears (listening) and mouth (speaking). Each runs only when your settings call for it, and each Launch works out which ones from the settings:

| Service | Job | Holds the Discord login? |
| --- | --- | --- |
| `discord` | The [connector](../../start/glossary.md#connector): the one bot login and the one voice connection. It carries the channel's audio in and the co-host's voice out. | Yes, the only one |
| `ears` | Listens: turns the audio the connector hears into text with [speech-to-text](../../start/glossary.md#stt) | No |
| `mouth` | Speaks: sends the co-host's voice to the connector to play | No |

Because only the connector logs in, `ears` and `mouth` need no Discord token, and any of the three can be restarted without the others. The connector ignores every bot account, so the co-host never answers its own voice.

## Steps

1. At `https://discord.com/developers`, create a new application and add a bot to it. Copy the bot's token.

2. On the bot's page, turn on the **Server Members** privileged intent.

3. Invite the bot to your server with the permissions **Connect** and **Speak** in the voice channel.

4. In Discord's advanced settings, turn on Developer Mode. Then right-click your server and choose to copy its ID, and do the same for the voice channel.

5. Set the bot's token as the credential `connections.discord.token`. On the dashboard's Settings screen, section **Discord**, paste it in the **Bot token** field and save: the field then shows **Set** and never shows the value. Or, from a terminal in the cohost folder, run this and paste the token at the prompt, which does not show it:

   ```bash
   mise run config:secret -- connections.discord.token
   ```

   cohost keeps the token encrypted in its [settings store](../operate/settings.md), never in a file of yours.

6. Set the server and voice channel IDs as the settings `connections.discord.guild_id` and `connections.discord.voice_channel_id`, in the same **Discord** section, or from the terminal. An ID is text: on the terminal keep the inner double quotes, because a YAML number loses digits:

   ```bash
   mise run config:set -- connections.discord.guild_id '"your-server-id"'
   mise run config:set -- connections.discord.voice_channel_id '"your-voice-channel-id"'
   ```

7. Make sure `connections.discord.enabled` is on (it is by default) in the **Discord** section. With it on, the bot token set and the server and voice channel filled in, the connector runs at the next Launch. `ears` runs when a source of `ears.sources` needs it, and the default `[discord]` does once the connector runs; `mouth` runs when an enabled output of `mouth.outputs` needs it, and the default `discord` output does too. Until then the Services screen shows each as an `Off` row with the reason.

8. Start them. In the dashboard press **Launch** again, or from a terminal:

   ```bash
   mise run cohostctl launch
   ```

   Launch starts each service and hands it its credentials, so the connector receives the bot token as it starts.

9. Join the voice channel yourself, unmuted, and say something.

## Where the voice goes

The co-host's voice goes to the outputs named under `mouth.outputs`, in the Settings screen's **Speech output** section. The output for the Discord channel is `discord`; `dryrun` is a test output that plays nothing. The connector's connection is set under `connections.discord`, in the **Discord** section, and its bot token is the credential `connections.discord.token`. The routing table, with the keys' defaults:

```yaml
connections:
  discord:
    enabled: true        # false = the connector idles and holds no connection
    guild_id: "123456789012345678"
    voice_channel_id: "123456789012345679"
mouth:
  outputs:
    discord:
      enabled: true      # false = mouth plays nothing
      gain_db: 0         # loudness on this output only, -40..12 dB
  fallback:
    min_interval_ms: 20000   # at most one fallback line per 20 s on an output
```

The `guild_id` and `voice_channel_id` shown are placeholders for your own IDs. To change a key from a terminal, use its path, such as `mise run config:set -- mouth.outputs.discord.gain_db -6`. A change applies at the service's next start, so restart it from the Services screen: `mouth` for a routing key, the connector for `connections.discord`. A change that turns one of the three services on or off applies at the next Launch.

The dashboard's sink page in a browser (often an [OBS](../../start/glossary.md#obs) [Browser Source](../../start/glossary.md#browser-source)) is a different [sink](../../start/glossary.md#sink), not one of these outputs: open it wherever else you want the voice. See [OBS and the voice on stream](obs.md).

Listening is a list of [audio sources](../../start/glossary.md#audio-source) in `ears.sources` (the **Hearing** section); it defaults to `[discord]`. Two others need no account: `http` (post audio clips to a local address) and `dir` (drop `.wav` files in a folder). The [configuration reference](../../advanced/reference/config.md) lists their keys.

## How you know it worked

- On the Services screen, `discord`, `ears` and `mouth` all show `up`. `ears` shows its Discord dependency as `ok`.
- When you speak in the channel, a `speech.heard` line with your display name and the source `discord` appears on the dashboard's live feed.
- When the co-host replies, you hear it in the channel.
- The co-host never answers its own voice.

## If it didn't

- **`discord` shows as an `Off` row.** Its reason names what is missing: `connections.discord.enabled` is off, the credential `connections.discord.token` is not set, or the server or voice channel is empty. Fill it in (steps 5 to 7) and press Launch.
- **`discord` stays unhealthy after a reboot, its log saying `waiting for credentials`.** [Docker](../../start/glossary.md#docker) restarted the [container](../../start/glossary.md#container), but only the dashboard or `mise run deliver` hands it the token. Start the dashboard; see [after a reboot](../operate/settings.md#after-a-reboot).
- **It joins but nothing is heard.** Check you turned on the **Server Members** intent, that the bot has **Connect** and **Speak** in that channel, and that the guild and channel IDs are the right ones.
- **It hears you but never speaks.** Check that `mouth` is running and that `mouth.outputs.discord.enabled` is `true`.
- **Voice quality or joining problems.** The Discord voice path depends on native audio libraries that have not yet been run against a real Discord server. If it fails to join, read the connector's log with `mise run cohostctl -- compose logs connector-discord` and open an issue.

More cases are on the [troubleshooting page](../troubleshooting.md).

## Next

Put the voice on your stream: [OBS and the voice on stream](obs.md).
