---
title: Settings, backups and recovery
description: Where cohost keeps its settings and credentials, how to change them in the app, the Store page, the recovery key, the control token and what to do when it is lost, what happens after a reboot, backups, export and import, moving to another PC, and recovery mode.
track: simple
verified: a86e930
---

# Settings, backups and recovery

Every setting, the co-host's personality, its emotion map and every credential (API keys, bot tokens, passwords) live in one place on your PC: the **settings store**. There is no settings file to edit by hand. You change things on the dashboard's **Settings** screen, and cohost backs the store up for you. Everything on this page is done in the app. This page covers where it all lives, how to change it, how to keep it safe and how to get it back when something goes wrong.

## What you need

- A finished install: [Install for real](../install/real-install.md) or [Try it with no accounts](../install/first-run.md). The first start of cohost creates the settings store and the master key, and its setup screen sets the control token.
- A password manager, for the two things setup shows you: the recovery key and the control token.
- cohost running (its AppImage, or `mise run app` in a development checkout). The recovery key and the master key's rotation are shown only in the cohost window, on the PC cohost runs on.

## Where your settings live

The settings store is one database file, `store/cohost.db` in cohost's data folder, `~/.local/share/cohost` (`cohost` under `XDG_DATA_HOME` when that is set). Backups go beside it in `store/backups/`. The data folder is the same whether you run the app or a development checkout, and it is what you copy to back cohost up as a whole, with cohost stopped; [Where cohost keeps its data](../install/real-install.md#where-cohost-keeps-its-data) lists what else it holds.

Credentials are stored encrypted (AES-256-GCM) under a **master key**, a small file kept outside the data folder: `~/.config/cohost/master.key`. Only you can read it (mode 0600). Because the key is outside the data folder, a copy of the data folder or of a backup carries no usable credential: keep the recovery key with it.

Your services never open the store. Before each start cohost hands every service a copy of the settings it reads, and after the start it hands over that service's credentials in memory only; nothing writes a credential to a file or an environment variable. cohost reads no setting from a `.env` file or the environment: even the choices about the stack itself (the [GPU](../../start/glossary.md#gpu) overlay, the speech server images, the Docker program) are the **Stack** section of the store, and where the dashboard listens is the app's `--host` flag.

The example settings, personality and emotion map the app carries (in the repository, `config/config.example.yaml`, `config/personality.example.md` and `config/expressions.example.yaml`) are the starting values of a new store, and the example settings file documents every setting. They change nothing in a store that already exists.

## Changing a setting

On the dashboard, open **Settings** and pick a section. Change a value, press **Check** to validate it and **Save** to store it. A value you stored is marked `saved`; one you never changed shows `default`. A change applies when the services that read it next start, and after a save a banner names them with a **Restart** button. The [dashboard tour](dashboard.md#the-settings-screen) covers the screen.

The **Stack** section (in the System group) holds `stack.gpu`, `stack.images.kokoro`, `stack.images.speaches` and `stack.docker_bin`. They apply at the next Launch, and saving them restarts nothing. So do the settings that turn an optional service on or off, such as `vision.enabled` or `connections.discord.enabled`: Launch works out from them which optional services run.

Each setting has a dotted path, such as `llm.model`, which the pages of this guide use to name it. A value is checked before it is stored, and a setting's **Reset** removes your value so the default applies again. Every setting is listed on the [configuration reference](../../advanced/reference/config.md).

**Credentials** are set separately, because they are never shown again once stored. On the Settings screen a credential has a masked field marked **Set** or **Not set**; type the value and save it, or clear it. A credential is never shown again, on any screen.

**The personality** is a document in the store. Edit it on the dashboard (**Settings**, then **Personality**). See [Personality](../tune/personality.md).

**The emotion map** (the `expressions` document) is a document in the store too. Edit it on the dashboard (**Settings**, then **Avatar**, the **Emotion map** card). See [Editing the emotion map](../connect/avatar.md#editing-the-emotion-map).

## The Store page

**Store** is the last entry of the Settings screen's System group. It holds the tools for the store as a whole, as cards in this order: **Check**, **Backups**, **Export**, **Import**, **Recovery key**, **Master key**, **Credentials** and **Ears listener key**. The sections below cover each. Everything on it that changes something needs the control token, as a save does; the cohost window needs none.

The **Check** card lists every problem that stops the store from being used, and says so when there is none; **Check again** reads it afresh.

The **Ears listener key** card shows, with **Show**, the key a program needs to send audio to `ears` and nothing else. The desktop audio helper is given it by the app, so you need it only for a program of your own ([Send audio to ears](../../advanced/extend/audio-in.md)). It changes when the control token is replaced.

## The recovery key

The master key's text is your **recovery key**. The setup screen shows it at first run. **Save it in your password manager.** It is the only way to get your stored credentials back if the key file is lost, for example after a disk failure or a reinstall of the operating system.

In the cohost window, the **Store** page's **Recovery key** card shows the key again (**Show**, then **Hide**); in any other browser the card says that the key is shown in the cohost app's window. Until you confirm you saved it, the dashboard shows a banner; the banner's **I have saved it** button, or the card's, clears it.

The same page has two more cards:

- **Master key**: **Rotate the master key**, in the cohost window only and after you type `rotate key`, makes a new master key, re-encrypts every credential under it and shows the new recovery key, which you save in place of the old one. The old key file is kept beside the new one as `master.key.rotated-<stamp>`, so backups taken before the rotation still open.
- **Credentials**: **Delete every stored credential**, after you type `delete credentials`, takes a backup, deletes them, ends every browser session and makes a new master key (save the new recovery key the cohost window shows). Enter your credentials again afterwards on the Settings screen.

If the key file is missing and the store holds credentials, cohost never makes a new key on its own: the app opens in [recovery mode](#recovery-mode), where you enter the recovery key to write the key file from it, restore a backup or, as a last resort, start the credentials over.

## The control token and the unlock link

The **control token** is the one password of the dashboard: every button that changes something needs it. You set it on the setup screen at first run, which shows a generated one once. Keep it in your password manager. The store keeps only a check value (an scrypt hash), never the token, and the token never goes in a file or a shell profile: the app refuses to start if your shell's environment defines `CONTROL_TOKEN`.

To replace it, open the Access panel (the **Locked** or **Unlocked** button in the header) and choose **Set a new control token**. A browser must give the current token to do that. Setting a token replaces the one before and locks every browser the dashboard had unlocked, at once; `ears` and the desktop audio helper need a restart afterwards, which the app offers.

### A lost control token

The cohost window needs no token, so it is where a lost one is replaced: on the PC cohost runs on, open the Access panel in the window, choose **Set a new control token**, and save the new token in your password manager. Where cohost runs without a window, do the same in the browser that opened the link it printed in its terminal, on that PC. Nothing else is lost: settings, credentials and backups stay as they are.

Most of the time you never type the token. The cohost window opens already unlocked. When cohost runs without a window, it prints an **unlock link** to its terminal each time it starts (never to its log file):

```text
Unlock this browser: http://127.0.0.1:3000/unlock?n=...
```

Opening it unlocks that browser for 90 days. Each link works once, within 10 minutes. For another browser, or once the link expired, make a fresh one in the cohost window or any unlocked browser: Access, **Unlock another browser**. A browser that is not unlocked asks for the token in the [Access dialog](dashboard.md#the-access-dialog).

A script or `curl` sends the token as `Authorization: Bearer <token>`. You never export the token to run one: the examples take it at a hidden prompt and hand it to `curl` on standard input, so it is in no environment variable, no command line and no file ([HTTP routes](../../advanced/reference/http.md#dashboard-operator-controls) shows the form).

## After a reboot

Credentials live only in memory inside the running [containers](../../start/glossary.md#container), so a reboot clears them. [Docker](../../start/glossary.md#docker) restarts the containers by itself, but they wait, showing `waiting for credentials` and unhealthy on the Services screen, until the app hands their credentials over again: start cohost, which delivers them as it starts and again whenever a service waits.

## Backups and restore

cohost backs the store up by itself at the dashboard's first start of each day (UTC) and before every import, restore or upgrade of the store's layout. To take one now, press **Back up now** on the **Store** page's **Backups** card.

Backups are `store/backups/cohost-<yyyymmddThhmmssZ>.db` in the data folder; the ten newest are kept. A backup holds credentials only encrypted, so it is useful only with the master key it was made under (or a rotated key file kept beside the current one). Keep your recovery key saved, and a backup is enough to get everything back.

To go back to a backup, press **Restore** beside it on that card. The restore checks the file first and refuses one that is damaged, from another build or under a key it does not have. It takes a backup of the current store before it replaces it. Settings apply at each service's next start. When the dashboard is in [recovery mode](#recovery-mode) with a damaged store, its screen lists the backups with a **Restore** button each.

## Export and import

An export is a readable YAML copy of your settings, the personality and the emotion map, good for keeping a copy, comparing two setups or moving to another PC. Both are cards of the **Store** page.

**Export** downloads the file. A comment at the top lists which credentials are set, never their values. With **Include credentials** the export also carries the credentials, encrypted with a passphrase you type twice (at least 12 characters); keep that passphrase as safe as the file.

**Import** takes an export file and first shows a plan: what would be added, changed or removed, and the credentials it would set. Nothing is written until you press **Import**. The import takes a backup first and then makes the store match the file: settings, personality and emotion map, and the credentials too when the file carries them (it asks for the passphrase). A file with any problem is refused whole, listing each problem. The file must be UTF-8: one in another encoding is refused by name, and nothing of it is imported.

## Moving to another PC

The simple way is an export with credentials:

1. On the old PC, export with **Include credentials** and choose a passphrase.
2. Copy the file to the new PC, and install cohost there with [Install for real](../install/real-install.md).
3. On the new PC, import the file, type the passphrase, then delete the file.

The new PC keeps the control token its setup showed.

The other way moves the store itself. Before you first start cohost on the new PC, put the master key file in the same place there (`~/.config/cohost/master.key`, mode 0600), so its first start does not make a new one. Install cohost, start it and finish setup, copy a backup from the old PC's `store/backups/` in the data folder to the same folder on the new PC, and restore it from the **Backups** card. The store then holds the old settings, credentials and control token.

## Recovery mode

When the dashboard starts and the store cannot be used, it does not exit. It serves a **Config recovery** screen in place of the usual ones, and its log says `config recovery mode: <cause>, <n> problems; fix them at <url>`. Services cannot start until it is fixed; **Stop the stack** still works. Once nothing is wrong, the dashboard starts normally by itself and the page reloads.

There are four causes:

| Cause | What it means | The fix on the screen |
| --- | --- | --- |
| Damaged store | The database fails its integrity check. | Restore one of the listed backups, or import an export file (with its passphrase, if it carries credentials). The damaged file is kept aside as `cohost.db.damaged-<stamp>`. |
| Newer store | The store was made by a newer build of cohost. | Update cohost to that build or a later one. |
| Missing key | The master key file is missing, is the wrong key, or can be read by other users. | Enter the recovery key under **Restore the master key** and press **Save key** (in the cohost window, or a browser on the same PC), or discard the stored credentials after typing `delete credentials`. For a permissions problem, run the `chmod 600` the message names. |
| Invalid settings | A stored setting fails this build's checks, typically after an update. | Set or reset each failing setting, or **Reset all failing keys**. |

For the first three causes, the unlock link and unlocked browsers do not work, because the browser's unlock is itself protected by the master key: the screen asks for the control token from your password manager. The cohost window needs no token for any cause. If even the token's check value cannot be read, the window is the only place the fix is made, and a browser's screen says so.

## How you know it worked

- The **Store** page's **Check** card reports no problem.
- The dashboard opens to its usual screens, not **Config recovery**, and **Settings** shows your values marked `saved`.
- After a reboot and a start of cohost, every service on the Services screen comes back `up`.

## If it didn't

- A program refuses and names the master key: the key file is missing or wrong. Enter your recovery key on the recovery screen the app opens. See [The recovery key](#the-recovery-key).
- The dashboard refuses to start and names `CONTROL_TOKEN`: your shell's environment defines it, for example from a shell profile. Remove it; the token is set in the app.
- Services stay `waiting for credentials`: start the app. See [After a reboot](#after-a-reboot).
- Anything else: [Troubleshooting](../troubleshooting.md).
