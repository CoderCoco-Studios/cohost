import { z } from "zod";
// @spec BUS-EVT-019
import { EMOTIONS } from "@cohost/config";

/** The emotions of the settings schema (CFG-SCH-007), as the enum the events carry. */
const Emotion = z.enum(EMOTIONS);

/**
 * Every message on the bus is one of these. Services only ever talk through
 * these events — never directly to each other — so any piece can be swapped.
 */
// @spec BUS-EVT-001
/**
 * `preview` on `control` (`say`), `brain.say`, `voice.utterance`, `voice.playing`, `voice.done` and `voice.failed`: an operator
 * line for the operator's ears only, which every consumer of the co-host's speech ignores (BUS-EVT-064). The literal `true`.
 */
// @spec BUS-EVT-064
export const LinePreview = z.literal(true);

/** What `voice.playing` and `voice.done` carry: the utterance, the clause `seq` (0 for a line that is not streamed) and the sink that reports it. */
const PlaybackReport = z.object({ id: z.string(), seq: z.number().int().nonnegative(), sink: z.string(), preview: LinePreview.optional() });

/**
 * `voice.done` also reports a line a `voice.stop` ended (BUS-EVT-031) and `final` (BUS-EVT-031): `spokenText` and
 * `unsaidText` only make sense with `interrupted`.
 */
const PlaybackDone = PlaybackReport.extend({
  interrupted: z.literal(true).optional(),
  final: z.literal(true).optional(),
  spokenText: z.string().optional(),
  unsaidText: z.string().optional(),
}).refine((d) => d.interrupted === true || (d.spokenText === undefined && d.unsaidText === undefined), { message: "spokenText and unsaidText need interrupted" });

/** Why a streamed reply ended before the model finished (event-bus design, Streamed lines); only with `last` (BUS-EVT-040). */
const CLAUSE_CUTS = ["repeat", "muted", "busy", "failed", "length", "stopped", "timeout", "vetoed", "tools"] as const;

/** The `origin` of a tool call: the event that caused it (BUS-EVT-043, BUS-EVT-049). */
const TOOL_ORIGINS = ["speech", "guest", "chat", "vision", "reminder", "dashboard", "idle"] as const;

/** A tool's name as the tools service registers it (BUS-EVT-043). */
const ToolName = z.string().regex(/^[A-Za-z0-9_-]{1,64}$/);

/** `tool.result` `reason` by status (BUS-EVT-045). */
const REFUSAL_REASONS = ["unknown_tool", "not_enabled", "acts_not_allowed", "not_approved", "definition_changed", "origin_not_allowed", "invalid_arguments", "server_down", "busy", "denied", "unconfirmed", "shutdown"] as const;
const ERROR_REASONS = ["tool_error", "unavailable", "limit"] as const;

/** A `tool.catalog` entry's `reason` (BUS-EVT-047). */
const CATALOG_REASONS = ["not_enabled", "acts_not_allowed", "not_approved", "changed", "server_down"] as const;

/** The line id an operator `say` carries on `control` (BUS-EVT-062): a UUID version 4, either case, kept unchanged. */
// @spec BUS-EVT-062
export const LineId = z.uuid({ version: "v4" });

/** One line's own voice (BUS-EVT-063): a non-empty name or blend in the form `voice.voice` takes; the engine's server judges it. */
// @spec BUS-EVT-063
export const LineVoice = z.string().min(1);
/** One line's own speed (BUS-EVT-063): the range of `voice.speed`. */
export const LineSpeed = z.number().min(0.25).max(4);

/** `control.routing` (`set_routing`, read by mouth): output id to its live `enabled` flag and, for `discord`, `gain_db`. */
export const RoutingPatch = z.record(z.string(), z.object({ enabled: z.boolean().optional(), gain_db: z.number().min(-40).max(12).optional() }).strict());

/**
 * `route` on `control` (`say`), `brain.say` and `voice.utterance`: the mouth output ids (`discord`, `dryrun`, `file`, `http`)
 * a line is for, or `["dashboard"]`, a preview's route (BUS-EVT-064). Absent means every enabled output; cortex and voice copy
 * it down unchanged, mouth reads it (BUS-EVT-023).
 */
export const LineRoute = z.array(z.string());

/**
 * Epoch-millisecond stamps along the speech path and the vision path, each stage adding its own and never changing a
 * received one (BUS-EVT-024, BUS-EVT-025). Every member is optional; the report that reads them is `cohostctl latency`.
 */
const Stamp = z.number().int().nonnegative();
// @spec BUS-EVT-024
export const Timing = z.object({
  audioEndedAt: Stamp.optional(),
  heardAt: Stamp.optional(),
  capturedAt: Stamp.optional(),
  describedAt: Stamp.optional(),
  focusedAt: Stamp.optional(),
  llmStartedAt: Stamp.optional(),
  llmEndedAt: Stamp.optional(),
  criticEndedAt: Stamp.optional(),
  /** Early reply (cortex): the sentence's close, the confirmation of a provisional focus and the hold of a provisional think (BUS-EVT-024). */
  closedAt: Stamp.optional(),
  confirmedAt: Stamp.optional(),
  heldAt: Stamp.optional(),
  /** Tool wait (cortex): the first `tool.request` of the reply and the last result that held its first clause back. */
  toolStartedAt: Stamp.optional(),
  toolEndedAt: Stamp.optional(),
});

export type Timing = z.infer<typeof Timing>;

/** The focus members of an `attention.focus`, reused on a confirm `attention.resolve` (BUS-EVT-010, BUS-EVT-057). */
// @spec BUS-EVT-065
const FocusRef = z.object({
  kind: z.enum(["chat", "speech", "vision", "reminder"]),
  /** The listening source of a speech focus, kept unchanged (BUS-EVT-051). */
  source: z.string().optional(),
  who: z.string().optional(),
  /** The chat source and the viewer's platform id, for chat focus (BUS-EVT-036). */
  platform: z.enum(["twitch", "youtube", "discord"]).optional(),
  userId: z.string().optional(),
  /** The Discord speaker id of a speech focus, so memory can reach a linked speaker's notes (BUS-EVT-061). */
  speakerId: z.string().optional(),
  text: z.string(),
  mention: z.boolean().default(false),
  /** The bus id of the one event the focus names (BUS-EVT-065). */
  eventId: z.string().optional(),
});

/** Why a withdrawn provisional focus was dropped (BUS-EVT-060). */
const WITHDRAW_REASONS = ["resumed", "muted", "paused", "forgotten", "superseded", "timeout"] as const;

/** A viewer named in a request: the display name, and the platform and platform id when the sender has them. */
const viewerRef = z.object({
  user: z.string(),
  platform: z.enum(["twitch", "youtube", "discord"]).optional(),
  userId: z.string().optional(),
  /** A voice speaker's Discord id (BUS-EVT-061). */
  speakerId: z.string().optional(),
});

export const EventPayloads = {
  /** A viewer said something (Twitch / YouTube / Discord text). */
  // @spec BUS-EVT-002, BUS-EVT-005
  "chat.message": z.object({
    platform: z.enum(["twitch", "youtube", "discord"]),
    user: z.string(),
    userId: z.string().optional(),
    /** The platform's id for this message, so a later `chat.removed` can name it. */
    messageId: z.string().optional(),
    text: z.string(),
    isMod: z.boolean().default(false),
    isSub: z.boolean().default(false),
    /** The co-host's name appeared in the message. */
    mentionsCohost: z.boolean().default(false),
    /** Set by test injection; absent on real events. */
    injected: z.boolean().optional(),
    remember: z.boolean().optional(),
  }),

  /**
   * A chat source took messages away: one message (`scope` message, named by `messageId`), everything one viewer said
   * (`scope` user, named by `userId`), or the whole chat (`scope` all). Published by the chat sources that can remove a message.
   */
  // @spec BUS-EVT-033, BUS-EVT-034, BUS-EVT-035
  "chat.removed": z
    .object({
      platform: z.enum(["twitch", "youtube", "discord"]),
      scope: z.enum(["message", "user", "all"]),
      messageId: z.string().optional(),
      userId: z.string().optional(),
      reason: z.string().optional(),
    })
    .superRefine((v, ctx) => {
      if (v.scope === "message" && !v.messageId) ctx.addIssue({ code: "custom", path: ["messageId"], message: "required when scope is message" });
      if (v.scope === "user" && !v.userId) ctx.addIssue({ code: "custom", path: ["userId"], message: "required when scope is user" });
    }),

  /** The eyes looked at the game and this is what they saw. */
  // @spec BUS-EVT-012, BUS-EVT-005, BUS-EVT-024
  "vision.summary": z.object({
    text: z.string(),
    /** True when materially different from the previous summary. */
    changed: z.boolean().default(true),
    /** `capturedAt` and `describedAt` of the look; absent on injected images (EYES-LOOK-006, EYES-INJ-017). */
    timing: Timing.optional(),
    /** Set by test injection; absent on real events. */
    injected: z.boolean().optional(),
    remember: z.boolean().optional(),
  }),

  /** Someone spoke in Discord voice and it was transcribed. */
  // @spec BUS-EVT-013, BUS-EVT-005, BUS-EVT-024, BUS-EVT-054
  "speech.heard": z.object({
    speaker: z.string(),
    speakerId: z.string().optional(),
    text: z.string(),
    durationMs: z.number(),
    /** `audioEndedAt` only, from ears. */
    timing: Timing.optional(),
    /** The listening source the speech came from (a connector tag, `http` or `dir`); absent on injected and older events. */
    source: z.string().optional(),
    /** Ties the final to the `speech.partial`s of its utterance (BUS-EVT-027); absent on events written before the field and on direct injections. */
    utteranceId: z.string().optional(),
    /** Early reply (BUS-EVT-054): the `seq` of the last `speech.early` of this utterance and its speech-to-text time, ms. */
    earlySeq: z.number().int().nonnegative().optional(),
    earlySttMs: z.number().int().nonnegative().optional(),
    /** Set when the final arrived after the early reply it answers had already been started (BUS-EVT-054). */
    earlyLate: z.literal(true).optional(),
    /** Set by test injection; absent on real events. */
    injected: z.boolean().optional(),
    remember: z.boolean().optional(),
  }),
  /** Words ears has firmed up so far in an utterance still being spoken; a later partial replaces it, `speech.heard` ends it. */
  // @spec BUS-EVT-026
  "speech.partial": z.object({
    speaker: z.string(),
    speakerId: z.string().optional(),
    source: z.string(),
    text: z.string(),
    utteranceId: z.string(),
    seq: z.number().int().nonnegative(),
    timing: Timing.optional(),
  }),

  /**
   * A provisional transcript of a sentence still being spoken, published after `after_ms` of pause (early reply). Carries no
   * injection flags: it is never a test input (BUS-EVT-059).
   */
  // @spec BUS-EVT-052, BUS-EVT-059
  "speech.early": z.object({
    speaker: z.string(),
    speakerId: z.string().optional(),
    source: z.string(),
    text: z.string(),
    utteranceId: z.string(),
    seq: z.number().int().nonnegative(),
    /** The speech-to-text time of this transcript, ms. */
    sttMs: z.number().int().nonnegative(),
    timing: Timing.optional(),
  }),
  /** Withdraws a `speech.early` whose sentence did not finish as it began (early reply); names it by `utteranceId` and `seq`. */
  // @spec BUS-EVT-053, BUS-EVT-059
  "speech.retracted": z.object({
    speaker: z.string(),
    speakerId: z.string().optional(),
    source: z.string(),
    utteranceId: z.string(),
    seq: z.number().int().nonnegative(),
  }),

  /** The brain decided to say something. Voice + avatar react to this. */
  // @spec BUS-EVT-014, BUS-EVT-005, BUS-EVT-023, BUS-EVT-024, BUS-EVT-037, BUS-EVT-058, BUS-EVT-063, BUS-EVT-064
  "brain.say": z.object({
    id: z.string(),
    text: z.string(),
    emotion: Emotion,
    gesture: z.string().optional(),
    /** Why it spoke, for the dashboard. */
    reason: z.string().optional(),
    /** Mouth outputs this line is for; absent = every enabled output. */
    route: LineRoute.optional(),
    /** The line's own voice and speed in place of the `voice.voice` and `voice.speed` settings (BUS-EVT-063). */
    voice: LineVoice.optional(),
    speed: LineSpeed.optional(),
    /** An operator preview, for the operator's ears only (BUS-EVT-064). */
    preview: LinePreview.optional(),
    /** Stamps from the spoken line that caused this one, plus cortex's own (CTX-THINK-SAY-006 to 008). */
    timing: Timing.optional(),
    /** Set by test injection; absent on real events. */
    injected: z.boolean().optional(),
    remember: z.boolean().optional(),
    /** The reply continues as `brain.clause` events of this line (BUS-EVT-037). */
    more: z.literal(true).optional(),
    /** The reply was started on a sentence still being spoken and confirmed by an interjecting focus (BUS-EVT-058). */
    interjected: z.literal(true).optional(),
  }),

  /**
   * One later clause of a streamed line (BUS-EVT-038..042). `seq` counts from 1 with clause 0 the `brain.say` text.
   * The closing event (`last`) carries `through` (0..seq) and may carry empty `text` and a `cut`.
   */
  // @spec BUS-EVT-038, BUS-EVT-039, BUS-EVT-040, BUS-EVT-041, BUS-EVT-042
  "brain.clause": z.object({
    id: z.string(),
    seq: z.number().int().min(1),
    text: z.string(),
    last: z.literal(true).optional(),
    through: z.number().int().nonnegative().optional(),
    cut: z.enum(CLAUSE_CUTS).optional(),
  }).strict().superRefine((d, ctx) => {
    if (d.last) {
      if (d.through === undefined) ctx.addIssue({ code: "custom", path: ["through"], message: "through is required with last" });
      else if (d.through > d.seq) ctx.addIssue({ code: "custom", path: ["through"], message: "through is above seq" });
    } else {
      if (d.through !== undefined) ctx.addIssue({ code: "custom", path: ["through"], message: "through needs last" });
      if (d.cut !== undefined) ctx.addIssue({ code: "custom", path: ["cut"], message: "cut needs last" });
      if (d.text === "") ctx.addIssue({ code: "custom", path: ["text"], message: "empty text is only on the closing event" });
    }
  }),

  /** The brain's current state, for the dashboard. */
  // @spec BUS-EVT-015
  "brain.status": z.object({
    state: z.enum(["idle", "thinking", "speaking", "muted"]),
    detail: z.string().optional(),
  }),

  // ---- brain regions talk to each other through these ----

  /** salience → cortex: something is worth responding to right now. */
  // @spec BUS-EVT-010, BUS-EVT-005, BUS-EVT-024, BUS-EVT-036, BUS-EVT-055
  "attention.focus": z.object({
    /** "mentioned" | "engaged" | "idle chatter" ... free text for the dashboard. */
    reason: z.string(),
    score: z.number(),
    /** The single event most worth replying to, if any. */
    focus: FocusRef.optional(),
    /** A focus on a sentence still being spoken (early reply): not yet confirmed; `true` or absent (BUS-EVT-055). */
    provisional: z.literal(true).optional(),
    /** The early transcript's `seq` and the utterance it belongs to, so a later `attention.resolve` can name it (BUS-EVT-055). */
    seq: z.number().int().nonnegative().optional(),
    utteranceId: z.string().optional(),
    /** `audioEndedAt` and `heardAt` of focused speech, or `capturedAt` and `describedAt` of focused vision (SAL-FOCUS-006). */
    timing: Timing.optional(),
    /** Set by test injection; absent on real events. */
    injected: z.boolean().optional(),
    remember: z.boolean().optional(),
  }),

  /**
   * salience → cortex: the outcome of a provisional focus (early reply), named by `utteranceId` and `seq`. `confirm` releases
   * the reply held for it and carries the focus members (BUS-EVT-057); `withdraw` drops it for one of the fixed reasons
   * (BUS-EVT-060). Any other member is stripped.
   */
  // @spec BUS-EVT-056, BUS-EVT-057, BUS-EVT-060, BUS-EVT-024
  "attention.resolve": z.discriminatedUnion("outcome", [
    z.object({
      utteranceId: z.string(),
      seq: z.number().int().nonnegative(),
      outcome: z.literal("confirm"),
      /** The focus's own reason, as on `attention.focus`. */
      reason: z.string().optional(),
      /** Set when the confirmed focus interjected on the sentence (BUS-EVT-056). */
      interjected: z.literal(true).optional(),
      /** The focus members a confirm carries (BUS-EVT-057): `score` is optional, as the contract tests read it. */
      score: z.number().optional(),
      focus: FocusRef.optional(),
      injected: z.boolean().optional(),
      remember: z.boolean().optional(),
      timing: Timing.optional(),
    }),
    z.object({
      utteranceId: z.string(),
      seq: z.number().int().nonnegative(),
      outcome: z.literal("withdraw"),
      /** Why the focus was dropped (BUS-EVT-060). */
      reason: z.enum(WITHDRAW_REASONS).optional(),
      interjected: z.literal(true).optional(),
      timing: Timing.optional(),
    }),
  ]),

  /** affect → everyone: the co-host's running mood. Decays on its own. */
  // @spec BUS-EVT-003
  "affect.state": z.object({
    /** -1 (miserable) .. 1 (delighted) */
    valence: z.number().min(-1).max(1),
    /** 0 (flat) .. 1 (buzzing) */
    arousal: z.number().min(0).max(1),
    /** Nearest canonical emotion, for the avatar's resting face and the prompt. */
    mood: Emotion,
    /** What last moved it, for the dashboard. */
    cause: z.string().optional(),
  }),

  /** cortex → memory: what do we remember that relates to this? */
  // @spec BUS-EVT-010
  "memory.recall.request": z.object({
    id: z.string(),
    query: z.string(),
    k: z.number().int().positive().optional(),
  }),
  /** memory → cortex: the answer. Empty list is a valid answer. */
  // @spec BUS-EVT-010
  "memory.recall.reply": z.object({
    id: z.string(),
    memories: z.array(
      z.object({
        ts: z.number(),
        kind: z.enum(["chat", "speech", "self", "note"]),
        who: z.string(),
        text: z.string(),
        similarity: z.number().optional(),
      }),
    ),
  }),

  /** memory → cortex: who this viewer is, emitted when they address the co-host. Carries no note text. */
  // @spec BUS-EVT-010, BUS-EVT-036
  "memory.viewer": z.object({
    user: z.string(),
    platform: z.enum(["twitch", "youtube", "discord"]).optional(),
    userId: z.string().optional(),
    isNew: z.boolean(),
    msgCount: z.number().int(),
    regular: z.boolean(),
  }),

  /** cortex → memory: the viewer notes for these names. The first is the viewer being replied to. */
  // @spec BUS-EVT-020
  "memory.notes.request": z.object({
    id: z.string(),
    viewers: z.array(viewerRef).nonempty(),
  }),
  /**
   * memory → cortex: the notes of each viewer memory resolved, no subscriber status. `text` is absent for
   * `health` and `family` notes, which carry only a handling hint. Carries note text: never forwarded to `/ws`.
   */
  // @spec BUS-EVT-020
  "memory.notes.reply": z.object({
    id: z.string(),
    viewers: z.array(
      z.object({
        user: z.string(),
        platform: z.enum(["twitch", "youtube", "discord"]).optional(),
        userId: z.string().optional(),
        speakerId: z.string().optional(),
        regular: z.boolean(),
        msgCount: z.number().int(),
        notes: z.array(
          z.object({
            layer: z.enum(["core", "recent"]),
            category: z.enum(["general", "health", "family"]),
            text: z.string().optional(),
            hint: z.string().optional(),
            strength: z.number().min(0).max(1),
          }),
        ),
      }),
    ),
  }),

  /** dashboard → memory: an owner operation on viewer notes (Viewers page). Never forwarded to the browser feed. */
  // @spec BUS-EVT-021
  "memory.viewers.request": z.union([
    z.object({ id: z.string(), op: z.literal("list"), query: z.string().optional() }),
    z.object({ id: z.string(), op: z.literal("get"), key: z.string() }),
    z.object({ id: z.string(), op: z.literal("delete_note"), noteId: z.string(), reason: z.string().optional() }),
    z.object({ id: z.string(), op: z.literal("restore"), deletionId: z.string() }),
    z.object({ id: z.string(), op: z.literal("clear"), key: z.string(), reason: z.string().optional() }),
    z.object({
      id: z.string(), op: z.literal("set_regular"), regular: z.boolean(), key: z.string().optional(), name: z.string().min(1).optional(),
    }).refine((d) => d.key !== undefined || d.name !== undefined, { message: "set_regular needs a key or a name" }),
    // Voice speakers: link a Discord user id to a chat viewer (by key or name), or remove the link (MEM-VWR-VOICE-005, MEM-VWR-VOICE-006).
    z.object({
      id: z.string(), op: z.literal("link_discord"), discordId: z.string().min(1), key: z.string().optional(), name: z.string().min(1).optional(),
    }).refine((d) => d.key !== undefined || d.name !== undefined, { message: "link_discord needs a key or a name" }),
    z.object({ id: z.string(), op: z.literal("unlink_discord"), discordId: z.string().min(1) }),
  ]),
  /** memory → dashboard: the answer, correlated by `id`. `data` is the operation's result. */
  // @spec BUS-EVT-021
  "memory.viewers.reply": z.object({
    id: z.string(),
    ok: z.boolean(),
    error: z.enum(["not_found", "failed"]).optional(),
    detail: z.string().optional(),
    data: z.unknown().optional(),
  }),

  /** Audio for an utterance is ready. envelope = mouth-open level per frame (0..1). */
  // @spec BUS-EVT-016, BUS-EVT-023, BUS-EVT-064
  "voice.utterance": z.object({
    id: z.string(),
    /** The clause this audio is (0 for a line that is not streamed); `(id, seq)` names one audio file. */
    seq: z.number().int().nonnegative(),
    text: z.string(),
    emotion: Emotion,
    gesture: z.string().optional(),
    /** Mouth outputs this line is for, copied from the `brain.say`; absent = every enabled output. */
    route: LineRoute.optional(),
    /** An operator preview, copied from the `brain.say` (BUS-EVT-064). */
    preview: LinePreview.optional(),
    durationMs: z.number(),
    envelopeHz: z.number(),
    envelope: z.array(z.number()),
    /**
     * Path on the voice service, relative to its base URL: `/audio/<id>-<seq>.wav`, one WAV per clause.
     */
    audioUrl: z.string(),
    sampleRate: z.number(),
    /** Set on clause 0 of a streamed line, copied from its `brain.say` (BUS-EVT-016). */
    more: z.literal(true).optional(),
  }),

  /** Playback of an utterance started somewhere (dashboard sink / Discord). Avatar syncs to this. */
  // @spec BUS-EVT-017, BUS-EVT-064
  "voice.playing": PlaybackReport,
  /** Playback of an utterance ended (or could not start) on a sink; `interrupted` marks a line a `voice.stop` ended. */
  // @spec BUS-EVT-017, BUS-EVT-031, BUS-EVT-064
  "voice.done": PlaybackDone,

  /** Order to stop speaking: every line (no `ids`) or the named lines only; salience publishes it, voice, mouth and cortex read it. */
  // @spec BUS-EVT-030
  "voice.stop": z.object({ reason: z.string(), ids: z.array(z.string()).optional() }),

  /**
   * A sink gave up on an utterance (it will not play, or a spoken fallback line plays in its place). `fallback` is
   * present exactly when the sink is playing a fallback clip for this id.
   */
  // @spec BUS-EVT-022, BUS-EVT-064
  "voice.failed": z.object({
    id: z.string(),
    seq: z.number().int().nonnegative(),
    sink: z.string(),
    reason: z.string(),
    fallback: z.object({ clip: z.string(), text: z.string() }).optional(),
    preview: LinePreview.optional(),
  }),

  /** Avatar's smoothed state, for the dashboard preview. */
  // @spec BUS-EVT-018
  "avatar.state": z.object({
    emotion: Emotion,
    intensity: z.number().min(0).max(1),
    mouthOpen: z.number().min(0).max(1),
    mouthSmile: z.number().min(0).max(1),
    /** Head angles in degrees. */
    headX: z.number().min(-90).max(90),
    headY: z.number().min(-90).max(90),
    headZ: z.number().min(-90).max(90),
    eyeX: z.number().min(-1).max(1),
    eyeY: z.number().min(-1).max(1),
    /** 0 open .. 1 closed. */
    blink: z.number().min(0).max(1),
    driver: z.string(),
    connected: z.boolean(),
  }),

  /** Operator controls from the dashboard. */
  // @spec BUS-EVT-004, BUS-EVT-023, BUS-EVT-062, BUS-EVT-063, BUS-EVT-064
  control: z.object({
    cmd: z.enum(["mute", "unmute", "say", "forget_context", "reload_personality", "pause", "resume", "set_routing"]),
    text: z.string().optional(),
    /** Service the command is addressed to; absent = every service. */
    target: z.string().optional(),
    /** `set_routing` (mouth): output id to its live `enabled` flag and, for `discord`, `gain_db`. */
    routing: RoutingPatch.optional(),
    /** `say`: the mouth outputs the line is for; absent = every enabled output. */
    route: LineRoute.optional(),
    /** `say`: the line id its `brain.say` is published under, minted by the dashboard page (BUS-EVT-062). */
    id: LineId.optional(),
    /** `say`: the line's own voice and speed, carried onto its `brain.say` (BUS-EVT-063). */
    voice: LineVoice.optional(),
    speed: LineSpeed.optional(),
    /** `say`: an operator preview, carried onto its `brain.say` (BUS-EVT-064). */
    preview: LinePreview.optional(),
  }),

  /**
   * dashboard → eyes/ears/chat/connector-discord: run this test input through the service's real
   * code path. Binaries never ride the stream; `uploadId` names the bytes the
   * dashboard stored in Redis (`Bus.putUpload`) and `contentType` their type.
   */
  // @spec BUS-EVT-006
  "inject.request": z.object({
    id: z.string(),
    target: z.enum(["eyes", "ears", "chat", "connector-discord", "tools"]),
    kind: z.enum(["image", "audio", "text"]),
    uploadId: z.string().optional(),
    contentType: z.string().optional(),
    text: z.string().optional(),
    meta: z
      .object({
        user: z.string().optional(),
        platform: z.enum(["twitch", "youtube", "discord"]).optional(),
        isMod: z.boolean().optional(),
        isSub: z.boolean().optional(),
        /** The listening source an injected audio clip stands in for (BUS-EVT-032). */
        source: z.string().optional(),
      })
      .optional(),
    remember: z.boolean(),
  }),

  /** eyes/ears/chat/connector-discord → dashboard: outcome of an inject.request, correlated by id. */
  // @spec BUS-EVT-007, BUS-EVT-066
  "inject.result": z.object({
    id: z.string(),
    ok: z.boolean(),
    detail: z.string().optional(),
    /** The bus id of the event the target published for the request (BUS-EVT-066). */
    eventId: z.string().optional(),
  }),

  /** A model's call of a tool (tools service, tool calling): what was asked, by which event, in which round. */
  // @spec BUS-EVT-043
  "tool.request": z.object({
    id: z.string(),
    tool: ToolName,
    arguments: z.record(z.string(), z.unknown()),
    origin: z.enum(TOOL_ORIGINS),
    round: z.number().int().min(1),
    listed: z.boolean(),
    injected: z.boolean().optional(),
  }),

  /**
   * The outcome of a `tool.request`, correlated by id. `reason` is allowed only with `refused` or `error`, and only
   * the reasons of that status (BUS-EVT-045). `truncated` and `mock` are the boolean `true` or absent (BUS-EVT-044).
   */
  // @spec BUS-EVT-044, BUS-EVT-045
  "tool.result": z.object({
    id: z.string(),
    tool: ToolName,
    status: z.enum(["ok", "error", "timeout", "refused"]),
    reason: z.enum([...REFUSAL_REASONS, ...ERROR_REASONS]).optional(),
    content: z.string(),
    durationMs: z.number().int().nonnegative(),
    truncated: z.literal(true).optional(),
    mock: z.literal(true).optional(),
  }).superRefine((d, ctx) => {
    if (d.reason === undefined) return;
    const allowed: readonly string[] = d.status === "refused" ? REFUSAL_REASONS : d.status === "error" ? ERROR_REASONS : [];
    if (!allowed.includes(d.reason)) ctx.addIssue({ code: "custom", path: ["reason"], message: `reason ${d.reason} does not go with status ${d.status}` });
  }),

  /** The tool catalog snapshot: the servers the tools come from, and every tool with its enablement and offer state. */
  // @spec BUS-EVT-046, BUS-EVT-047
  "tool.catalog": z.object({
    intervalMs: z.number().int().positive(),
    mode: z.enum(["live", "mock"]),
    servers: z.array(z.object({
      name: z.string(),
      state: z.enum(["ok", "down", "auth", "mock"]),
      external: z.boolean(),
      /** The tools the server listed that the catalog left out (its limits or an unlistable definition). */
      left_out: z.number().int().nonnegative(),
      detail: z.string().optional(),
    })),
    tools: z.array(z.object({
      name: z.string(),
      description: z.string(),
      parameters: z.record(z.string(), z.unknown()),
      label: z.enum(["read", "acts", "unlabelled"]),
      effect: z.enum(["read", "acts"]),
      enabled: z.boolean(),
      acts: z.boolean(),
      chat: z.boolean(),
      confirm: z.boolean(),
      offered: z.boolean(),
      server: z.string().optional(),
      title: z.string().optional(),
      hash: z.string().optional(),
      reason: z.enum(CATALOG_REASONS).optional(),
    })),
  }),

  /** A timer the co-host set, or one that came due: `missed` only as the boolean `true` (BUS-EVT-048). */
  // @spec BUS-EVT-048
  "tool.timer": z.object({
    id: z.string(),
    note: z.string(),
    setAt: z.number().int(),
    dueAt: z.number().int(),
    missed: z.literal(true).optional(),
  }),

  /** A tool call that waits for the owner's confirmation before it runs (BUS-EVT-049). */
  // @spec BUS-EVT-049
  "tool.confirm": z.object({
    id: z.string(),
    tool: ToolName,
    arguments: z.record(z.string(), z.unknown()),
    origin: z.enum(TOOL_ORIGINS),
    expiresAt: z.number().int(),
  }),

  /** The owner's answer to a `tool.confirm`, correlated by id (BUS-EVT-050). */
  // @spec BUS-EVT-050
  "tool.answer": z.object({
    id: z.string(),
    allow: z.boolean(),
  }),

  /** Audit record of a start/stop/restart attempt made through the service controller. */
  // @spec BUS-EVT-008
  "service.lifecycle": z.object({
    service: z.string(),
    action: z.enum(["start", "stop", "restart"]),
    /** Who asked: "dashboard" for HTTP callers, "cohostctl" for the CLI. */
    by: z.string(),
    ok: z.boolean(),
    detail: z.string().optional(),
  }),

  /**
   * Liveness/readiness report from a service. Carried on the separate
   * `cohost:health` stream (see publishHealth), never on `cohost:events`.
   */
  // @spec BUS-EVT-009
  "service.heartbeat": z.object({
    service: z.string(),
    /** Unique per process (the bus consumer name). */
    instance: z.string(),
    pid: z.number().int(),
    version: z.string(),
    /** Epoch ms the process started; constant for its lifetime. */
    startedAt: z.number(),
    state: z.enum(["starting", "ready", "degraded", "stopping"]),
    deps: z.record(z.string(), z.enum(["ok", "down", "n/a"])),
    /** "live" | "mock" | "off" by convention. */
    mode: z.string(),
    detail: z.string().optional(),
    intervalMs: z.number().int().positive(),
  }),
} as const;

export type EventType = keyof typeof EventPayloads;
export type EventData<T extends EventType> = z.infer<(typeof EventPayloads)[T]>;
export type EventInput<T extends EventType> = z.input<(typeof EventPayloads)[T]>;

export interface BusEvent<T extends EventType = EventType> {
  /** Redis stream id, e.g. "1718000000000-0" */
  id: string;
  type: T;
  ts: number;
  source: string;
  data: EventData<T>;
}

// @spec BUS-EVT-001
export const EVENT_TYPES = Object.keys(EventPayloads) as EventType[];

/** A partial older than this (ms, from its envelope `ts`) is stale (BUS-EVT-028). */
export const PARTIAL_STALE_MS = 5000;

// @spec BUS-EVT-028, BUS-EVT-029
/**
 * Whether the latest `speech.partial` of an utterance is stale: `PARTIAL_STALE_MS` have passed since its `ts`, or `later`
 * holds the final with its `utteranceId`, or a partial or final of the same speaker and source with a different
 * `utteranceId`. A `speech.heard` with no `utteranceId` stales nothing.
 */
export function isPartialStale(partial: BusEvent<"speech.partial">, later: readonly BusEvent[], now: number): boolean {
  if (now - partial.ts >= PARTIAL_STALE_MS) return true;
  const p = partial.data;
  return later.some((ev) => {
    if (ev.type !== "speech.heard" && ev.type !== "speech.partial") return false;
    const d = ev.data as { speaker: string; source?: string; utteranceId?: string };
    if (d.utteranceId === undefined) return false;
    if (ev.type === "speech.heard" && d.utteranceId === p.utteranceId) return true;
    return d.speaker === p.speaker && d.source === p.source && d.utteranceId !== p.utteranceId;
  });
}
