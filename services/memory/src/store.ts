import pg from "pg";
import { urls, type Config, type Logger } from "@cohost/config";
import type { Embedder } from "@cohost/llm";
import { tracked } from "@cohost/shared";
import type { ReflectCursor } from "./cursor.js";
import {
  checkedDiscordId, clamp01, effectiveStrength, looksLikeKey, isVoiceKey, reinforcedStrength, voiceKey, withDefaultHint,
  type Category, type DeletionRow, type Layer, type LinkResult, type LinkRow, type NewNote, type NoteOp, type NoteRow, type ViewerRow, type ViewerSummary,
} from "./notes.js";

export type MemoryKind = "chat" | "speech" | "self";

export type ChatPlatform = "twitch" | "youtube" | "discord";

/** The chat ids a `chat` row records (MEM-EPI-WRITE-009); absent on every other kind. */
export interface ChatIds {
  platform?: ChatPlatform;
  userId?: string;
  messageId?: string;
}

export interface Memory extends ChatIds {
  id: number;
  ts: Date;
  kind: MemoryKind;
  who: string;
  text: string;
  similarity?: number;
  /** Set by `recentSince` on Postgres: `ts` as ISO UTC text with microsecond precision (a JS `Date` keeps only milliseconds). */
  tsText?: string;
}

/** What the region needs from a memory store: Postgres-backed (MemoryStore) or in-process (InMemoryStore). */
export interface MemoryBackend {
  init(): Promise<void>;
  /**
   * Open the store for a read-mostly one-shot (`reflect`): no schema work and no embedder call. Rejects when the tables the
   * service creates are missing; resolves at once for the in-process store (MEM-REFLECT-011).
   */
  connect(): Promise<void>;
  /**
   * Re-embed every stored vector with the store's embedder and move the vector columns to its dimension (MEM-RT-REEMBED-001).
   * `tables` has one entry per migrated table with the rows embedded by this call, empty when nothing needed migrating.
   */
  reembed(onProgress?: (table: string, done: number) => void): Promise<ReembedResult>;
  remember(kind: MemoryKind, who: string, text: string, ids?: ChatIds): Promise<void>;
  recall(query: string, k?: number): Promise<Memory[]>;
  /**
   * Delete the stored `chat` rows a removal names (MEM-EPI-FORGET-002..004): `message` by platform and message id, `user` by platform and user id,
   * `all` nothing. Deletes nothing, and raises nothing, when no row matches (MEM-EPI-FORGET-005).
   */
  forgetChat(removal: ChatRemoval): Promise<void>;
  /** Count one chat line for the viewer: upsert by `key` (a `viewerKey`, stored as given, MEM-VWR-VIEWER-008), keep `display` and the subscriber flag current, claim a matching placeholder row (MEM-VWR-REG-004). */
  touchViewer(userKey: string, display: string, opts?: { isSub?: boolean }): Promise<ViewerTouch>;
  getViewer(userKey: string): Promise<ViewerRow | undefined>;
  /** The chat viewer a Discord speaker id is linked to (MEM-NOTES-SURF-008); undefined when the id has no link or the id is refused (MEM-VWR-VOICE-011). */
  getLinkedViewer(discordId: string): Promise<ViewerRow | undefined>;
  /**
   * The name-keyed viewer (MEM-NOTES-SURF-006) whose display equals `name` case-insensitively, the latest `last_seen` when several do: a chat row keyed
   * `<platform>:name:<name>` or an owner placeholder (MEM-VWR-REG-003). Never an id-keyed chat row or a voice row, whatever its display.
   */
  findNameKeyedViewerByDisplay(name: string): Promise<ViewerRow | undefined>;
  /** The viewer's row, created with `msg_count` 0 when missing (claiming a matching placeholder like `touchViewer` does) and never counting a message: capture's way to write a note before the `memory` group has seen the line (MEM-NOTES-CAPTURE-011). */
  ensureViewer(userKey: string, display: string): Promise<ViewerRow>;
  /**
   * A speaker heard in Discord voice: resolve their viewer (the linked chat viewer, else the voice viewer `discord:<id>`), create the
   * voice row when missing with no messages counted, and refresh `last_seen` and the Discord display name (MEM-VWR-VOICE-001).
   */
  touchSpeaker(speakerId: string, display: string): Promise<ViewerRow>;
  /**
   * Link a Discord id to the chat viewer named by `target` (a key or a display name): the voice viewer's notes and deletions move over, dirty,
   * and the voice row goes; undefined when no such non-voice viewer exists (MEM-VWR-VOICE-005).
   */
  linkDiscord(discordId: string, target: string): Promise<LinkResult | undefined>;
  /** Remove a Discord id's link, leaving every note where it is; false when the id was not linked (MEM-VWR-VOICE-006). */
  unlinkDiscord(discordId: string): Promise<boolean>;
  /** The Discord ids linked to a viewer (MEM-NOTES-VOICE-009). */
  listLinks(userKey: string): Promise<LinkRow[]>;
  /** Embed `text` with the same embedder the store uses for notes, so the vectors compare with stored note and deletion embeddings (MEM-NOTES-CAPTURE-005). */
  embedText(text: string): Promise<number[]>;
  /** Set or clear the owner's regular flag by key or display name; a name with no row gets a placeholder when setting (MEM-VWR-REG-003). Clearing a name with no row returns undefined. */
  setRegular(keyOrName: string, regular: boolean): Promise<ViewerRow | undefined>;
  insertNote(note: NewNote): Promise<NoteRow>;
  /** Reinforce a note with a fresh mention (MEM-NOTES-NOTE-005); undefined when it no longer exists. */
  reinforceNote(id: number): Promise<NoteRow | undefined>;
  listNotes(userKey: string): Promise<NoteRow[]>;
  /** Record `at` as the time these notes were last sent to the cortex (MEM-NOTES-SURF-004); not a content change, so version and dirty stay. */
  markSurfaced(noteIds: number[], at: Date): Promise<void>;
  listDeletions(userKey: string): Promise<DeletionRow[]>;
  /** Delete a note and record it (with its effective strength and the trimmed reason, none when blank); false when it does not exist. */
  deleteNote(id: number, reason?: string): Promise<boolean>;
  /** Viewers newest-seen first with their stored-note counts, optionally only those whose display contains `query` (case-insensitive, literal); `limit` defaults to 500 (MEM-NOTES-ADMIN-001). */
  listViewers(opts?: { query?: string; limit?: number }): Promise<ViewerSummary[]>;
  /** Undo a deletion: recreate the note with its recorded strength from now, clean, and delete the record (MEM-NOTES-ADMIN-004); undefined when the record does not exist. */
  restoreDeletion(id: number): Promise<NoteRow | undefined>;
  /** Delete every note of a viewer as `deleteNote` does, giving each record the same reason; returns how many (MEM-NOTES-ADMIN-005). */
  clearNotes(userKey: string, reason?: string): Promise<number>;
  dirtyNoteCount(): Promise<number>;
  /** Keys of viewers with at least one dirty note. */
  dirtyViewerKeys(): Promise<string[]>;
  /** Apply a consolidation pass's changes for one viewer in one transaction, each only while the note's version is unchanged (MEM-NOTES-CONSOL-007). */
  commitViewer(userKey: string, ops: NoteOp[]): Promise<void>;
  /** Delete deletion records without a reason older than `olderThan`; returns how many. */
  purgeSoftDeletions(olderThan: Date): Promise<number>;
  /** Run `fn` holding the consolidation lock; `{ ran: false }` when another pass holds it (MEM-NOTES-CONSOL-010). */
  withConsolidationLock<T>(fn: () => Promise<T>): Promise<{ ran: true; value: T } | { ran: false }>;
  recentSince(after: ReflectCursor, limit?: number): Promise<Memory[]>;
  getMeta(k: string): Promise<string | undefined>;
  setMeta(k: string, v: string): Promise<void>;
  close(): Promise<void>;
}

export interface ReembedResult {
  /** The embedder's vector dimension. */
  dims: number;
  tables: Record<string, number>;
}

/** A `chat.removed` as the store needs it (MEM-EPI-FORGET-002..004). */
export interface ChatRemoval {
  platform: ChatPlatform;
  scope: "message" | "user" | "all";
  messageId?: string;
  userId?: string;
}

export interface ViewerTouch {
  msgCount: number;
  isNew: boolean;
  /** MEM-VWR-REG-001. */
  regular: boolean;
}

/** The `memories` table already exists with a different vector size than the configured embedder produces. */
export class DimensionMismatchError extends Error {
  readonly code = "MEMORY_DIM_MISMATCH";
  constructor(readonly tableDims: number, readonly embedderDims: number) {
    super(
      `memories table has vector(${tableDims}) but the configured embedder produces ${embedderDims}-dimension vectors; ` +
      "use the embedder the table was created with, or start from an empty database",
    );
    this.name = "DimensionMismatchError";
  }
}

/**
 * Long-term memory: every meaningful exchange is embedded and stored in
 * Postgres (pgvector). Recall = cosine similarity against the current moment.
 * Viewer table tracks who's a regular.
 */
export class MemoryStore implements MemoryBackend {
  private pool: pg.Pool;
  private dims: number | undefined;

  /** Every pool query goes through here so `onQuery` sees each outcome. */
  private run = tracked(<R>(go: () => Promise<R>) => go(), (ok) => this.onQuery?.(ok));

  /** `onQuery(ok)` is called after every Postgres query with its outcome (feeds `deps.postgres`). */
  constructor(
    private llm: Embedder,
    private cfg: Config["brain"]["memory"],
    private log: Logger,
    private onQuery?: (ok: boolean) => void,
    /** Milliseconds since the epoch; injectable so note fade and retention are testable. */
    private clock: () => number = Date.now,
  ) {
    this.pool = new pg.Pool({ connectionString: urls.database(), max: 4 });
  }

  // @spec MEM-RT-HEALTH-005
  private query<R extends pg.QueryResultRow = pg.QueryResultRow>(sql: string, params?: unknown[]): Promise<pg.QueryResult<R>> {
    return this.run(() => this.pool.query<R>(sql, params)) as Promise<pg.QueryResult<R>>;
  }

  // @spec MEM-RT-STORE-001
  // @spec MEM-RT-STORE-004
  async init(): Promise<void> {
    // Probe embedding size so the table matches whatever model is configured.
    this.dims = (await this.llm.embed("hello")).length;
    await this.query("CREATE EXTENSION IF NOT EXISTS vector");
    await this.query(`
      CREATE TABLE IF NOT EXISTS memories (
        id BIGSERIAL PRIMARY KEY,
        ts TIMESTAMPTZ NOT NULL DEFAULT now(),
        kind TEXT NOT NULL,
        who TEXT NOT NULL,
        text TEXT NOT NULL,
        embedding vector(${this.dims}),
        platform TEXT,
        user_id TEXT,
        message_id TEXT
      )`);
    await this.checkDimensions();
    await this.query("CREATE INDEX IF NOT EXISTS memories_platform_message_idx ON memories (platform, message_id)");
    await this.query("CREATE INDEX IF NOT EXISTS memories_platform_user_idx ON memories (platform, user_id)");
    await this.query(`
      CREATE TABLE IF NOT EXISTS viewers (
        user_key TEXT PRIMARY KEY,
        display TEXT NOT NULL,
        first_seen TIMESTAMPTZ NOT NULL DEFAULT now(),
        last_seen TIMESTAMPTZ NOT NULL DEFAULT now(),
        msg_count INT NOT NULL DEFAULT 0,
        regular_manual BOOLEAN NOT NULL DEFAULT false,
        is_sub BOOLEAN NOT NULL DEFAULT false,
        placeholder BOOLEAN NOT NULL DEFAULT false
      )`);
    await this.query("CREATE INDEX IF NOT EXISTS viewers_placeholder_idx ON viewers (lower(display)) WHERE placeholder");
    await this.query(`
      CREATE TABLE IF NOT EXISTS viewer_notes (
        id BIGSERIAL PRIMARY KEY,
        user_key TEXT NOT NULL REFERENCES viewers (user_key) ON UPDATE CASCADE ON DELETE CASCADE,
        layer TEXT NOT NULL,
        category TEXT NOT NULL,
        text TEXT NOT NULL,
        hint TEXT,
        strength DOUBLE PRECISION NOT NULL,
        strength_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        mentions INT NOT NULL DEFAULT 1,
        dirty BOOLEAN NOT NULL DEFAULT true,
        version INT NOT NULL DEFAULT 1,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        last_surfaced_at TIMESTAMPTZ,
        embedding vector(${this.dims})
      )`);
    await this.query(`
      CREATE TABLE IF NOT EXISTS viewer_note_deletions (
        id BIGSERIAL PRIMARY KEY,
        user_key TEXT NOT NULL REFERENCES viewers (user_key) ON UPDATE CASCADE ON DELETE CASCADE,
        layer TEXT NOT NULL,
        category TEXT NOT NULL,
        text TEXT NOT NULL,
        hint TEXT,
        strength DOUBLE PRECISION NOT NULL,
        reason TEXT,
        deleted_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        embedding vector(${this.dims})
      )`);
    // @spec MEM-VWR-VOICE-010
    await this.query(`
      CREATE TABLE IF NOT EXISTS viewer_links (
        discord_id TEXT PRIMARY KEY,
        user_key TEXT NOT NULL REFERENCES viewers (user_key) ON UPDATE CASCADE ON DELETE CASCADE,
        discord_display TEXT,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
      )`);
    await this.query("CREATE INDEX IF NOT EXISTS viewer_links_user_idx ON viewer_links (user_key)");
    await this.query("CREATE INDEX IF NOT EXISTS viewer_notes_user_idx ON viewer_notes (user_key)");
    await this.query("CREATE INDEX IF NOT EXISTS viewer_notes_dirty_idx ON viewer_notes (user_key) WHERE dirty");
    await this.query("CREATE INDEX IF NOT EXISTS viewer_note_deletions_user_idx ON viewer_note_deletions (user_key)");
    await this.query(`
      CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL)`);
    await this.query(
      "CREATE INDEX IF NOT EXISTS memories_embedding_idx ON memories USING hnsw (embedding vector_cosine_ops)",
    ).catch((e) => this.log.warn({ e: String(e) }, "hnsw index not created (fine on tiny tables)"));
    this.log.info({ dims: this.dims }, "memory ready");
  }

  // @spec MEM-REFLECT-011
  async connect(): Promise<void> {
    const { rows } = await this.query<{ memories: string | null; meta: string | null }>(
      "SELECT to_regclass('memories') AS memories, to_regclass('meta') AS meta",
    );
    if (!rows[0]?.memories || !rows[0]?.meta) {
      throw new Error("the memory tables do not exist yet: start the memory service once so it creates them");
    }
  }

  // @spec MEM-RT-REEMBED-001, MEM-RT-REEMBED-002, MEM-RT-REEMBED-003
  /**
   * New vectors go into `embedding_new` first and the swap of every table's column happens in one transaction at the end,
   * so a failed run leaves the old columns serving and a rerun embeds only the rows without a new vector. Callers hold the
   * consolidation lock and have the memory service stopped (its startup refuses a mismatching table anyway).
   */
  async reembed(onProgress?: (table: string, done: number) => void): Promise<ReembedResult> {
    const dims = (await this.llm.embed("hello")).length;
    this.dims = dims;
    const todo: { name: string; select: string }[] = [];
    for (const t of REEMBED_TABLES) {
      const { rows: present } = await this.query<{ present: string | null }>("SELECT to_regclass($1) AS present", [t.name]);
      if (!present[0]?.present) continue;
      const have = await this.columnDims(t.name, "embedding");
      if (have === undefined || have === dims) continue;
      todo.push({ name: t.name, select: t.select });
    }
    const tables: Record<string, number> = {};
    for (const t of todo) {
      const staged = await this.columnDims(t.name, "embedding_new");
      if (staged !== undefined && staged !== dims) await this.query(`ALTER TABLE ${t.name} DROP COLUMN embedding_new`);
      await this.query(`ALTER TABLE ${t.name} ADD COLUMN IF NOT EXISTS embedding_new vector(${dims})`);
      let done = 0;
      for (;;) {
        const { rows } = await this.query<{ id: string; who?: string; text: string }>(t.select);
        if (rows.length === 0) break;
        for (const r of rows) {
          const emb = await this.llm.embed(t.name === "memories" ? `${r.who}: ${r.text}` : r.text.trim());
          await this.query(`UPDATE ${t.name} SET embedding_new = $1 WHERE id = $2`, [toVector(emb), r.id]);
          done++;
        }
        onProgress?.(t.name, done);
      }
      tables[t.name] = done;
    }
    if (todo.length === 0) return { dims, tables };
    // Every row of every table has a vector of the new size: swap all the columns at once.
    const client = await this.pool.connect();
    const q = (sql: string) => this.run(() => client.query(sql));
    try {
      await q("BEGIN");
      for (const t of todo) {
        await q(`ALTER TABLE ${t.name} DROP COLUMN embedding`);
        await q(`ALTER TABLE ${t.name} RENAME COLUMN embedding_new TO embedding`);
      }
      await q("COMMIT");
    } catch (err) {
      await q("ROLLBACK").catch(() => {});
      throw err;
    } finally {
      client.release();
    }
    if (todo.some((t) => t.name === "memories")) {
      await this.query("CREATE INDEX IF NOT EXISTS memories_embedding_idx ON memories USING hnsw (embedding vector_cosine_ops)")
        .catch((e) => this.log.warn({ e: String(e) }, "hnsw index not created (fine on tiny tables)"));
    }
    this.log.info({ dims, tables }, "re-embedded");
    return { dims, tables };
  }

  /** The declared dimension of `table.col` (pgvector keeps it in `atttypmod`), undefined when the column does not exist or is unconstrained. */
  private async columnDims(table: string, col: string): Promise<number | undefined> {
    const { rows } = await this.query<{ dims: number }>(
      "SELECT atttypmod AS dims FROM pg_attribute WHERE attrelid = to_regclass($1) AND attname = $2 AND NOT attisdropped",
      [table, col],
    );
    const d = Number(rows[0]?.dims);
    return d > 0 ? d : undefined;
  }

  // @spec MEM-RT-STORE-002
  /** pgvector keeps a column's dimension in `atttypmod` (-1 when unconstrained). */
  private async checkDimensions(): Promise<void> {
    const { rows } = await this.query<{ dims: number }>(
      "SELECT atttypmod AS dims FROM pg_attribute WHERE attrelid = to_regclass('memories') AND attname = 'embedding'",
    );
    const tableDims = Number(rows[0]?.dims);
    if (tableDims > 0 && tableDims !== this.dims) throw new DimensionMismatchError(tableDims, this.dims!);
  }

  // @spec MEM-EPI-WRITE-004, MEM-EPI-WRITE-005
  // @spec MEM-EPI-WRITE-009
  async remember(kind: MemoryKind, who: string, text: string, ids: ChatIds = {}): Promise<void> {
    try {
      const emb = await this.llm.embed(`${who}: ${text}`);
      await this.query(
        "INSERT INTO memories (kind, who, text, embedding, platform, user_id, message_id) VALUES ($1,$2,$3,$4,$5,$6,$7)",
        [kind, who, text, toVector(emb), ids.platform ?? null, ids.userId ?? null, ids.messageId ?? null],
      );
    } catch (err) {
      this.log.warn({ err }, "remember failed");
    }
  }

  // @spec MEM-EPI-RECALL-002, MEM-EPI-RECALL-003, MEM-EPI-RECALL-004, MEM-EPI-RECALL-005, MEM-EPI-RECALL-006
  async recall(query: string, k = this.cfg.recall_k): Promise<Memory[]> {
    if (k <= 0) return [];
    try {
      const emb = toVector(await this.llm.embed(query));
      const { rows } = await this.query<MemoryRow & { similarity: number }>(
        `SELECT id, ts, kind, who, text, platform, user_id, message_id, 1 - (embedding <=> $1) AS similarity
           FROM memories
          WHERE ts < now() - interval '2 minutes'
          ORDER BY embedding <=> $1
          LIMIT $2`,
        [emb, k],
      );
      return rows.filter((r) => r.similarity >= this.cfg.min_similarity).map(memoryFromRow);
    } catch (err) {
      this.log.warn({ err }, "recall failed");
      return [];
    }
  }

  // @spec MEM-EPI-FORGET-002, MEM-EPI-FORGET-003, MEM-EPI-FORGET-004, MEM-EPI-FORGET-005
  async forgetChat(r: ChatRemoval): Promise<void> {
    if (r.scope === "message") {
      await this.query("DELETE FROM memories WHERE kind = 'chat' AND platform = $1 AND message_id = $2", [r.platform, r.messageId]);
    } else if (r.scope === "user") {
      await this.query("DELETE FROM memories WHERE kind = 'chat' AND platform = $1 AND user_id = $2", [r.platform, r.userId]);
    }
  }

  // @spec MEM-VWR-VIEWER-001, MEM-VWR-VIEWER-003, MEM-VWR-VIEWER-008, MEM-VWR-REG-001, MEM-VWR-REG-004, MEM-VWR-REG-005
  async touchViewer(userKey: string, display: string, opts: { isSub?: boolean } = {}): Promise<ViewerTouch> {
    const key = userKey;
    const isSub = opts.isSub ?? false;
    type Counted = { msg_count: number; regular_manual: boolean };
    // A placeholder the owner created before this viewer chatted is re-keyed to the viewer's key (only when that key has no row yet).
    const claimed = await this.query<Counted>(
      `UPDATE viewers SET user_key = $1, display = $2, placeholder = false, msg_count = msg_count + 1, last_seen = now(), is_sub = $3
        WHERE user_key = (SELECT p.user_key FROM viewers p
                           WHERE p.placeholder AND lower(p.display) = lower($2)
                             AND NOT EXISTS (SELECT 1 FROM viewers e WHERE e.user_key = $1)
                           ORDER BY p.last_seen DESC LIMIT 1)
        RETURNING msg_count, regular_manual`,
      [key, display, isSub],
    );
    const { rows } = claimed.rows.length ? claimed : await this.query<Counted>(
      `INSERT INTO viewers (user_key, display, msg_count, is_sub) VALUES ($1,$2,1,$3)
       ON CONFLICT (user_key) DO UPDATE SET display = EXCLUDED.display, last_seen = now(), msg_count = viewers.msg_count + 1, is_sub = EXCLUDED.is_sub, placeholder = false
       RETURNING msg_count, regular_manual`,
      [key, display, isSub],
    );
    const r = rows[0]!;
    return { msgCount: r.msg_count, isNew: r.msg_count <= 1, regular: r.regular_manual || r.msg_count > this.cfg.regular_messages };
  }

  async getViewer(userKey: string): Promise<ViewerRow | undefined> {
    const { rows } = await this.query<ViewerSql>(`SELECT ${VIEWER_COLS} FROM viewers WHERE user_key = $1 AND ${READABLE_VIEWER}`, [userKey]);
    return rows[0] && this.toViewer(rows[0]);
  }

  // @spec MEM-NOTES-SURF-008
  async getLinkedViewer(discordId: string): Promise<ViewerRow | undefined> {
    let id: string;
    try { id = checkedDiscordId(discordId); } catch { return undefined; }
    const { rows } = await this.query<ViewerSql>(
      `SELECT ${VIEWER_COLS} FROM viewers WHERE user_key = (SELECT user_key FROM viewer_links WHERE discord_id = $1) AND ${READABLE_VIEWER}`,
      [id],
    );
    return rows[0] && this.toViewer(rows[0]);
  }

  // @spec MEM-NOTES-SURF-006, MEM-NOTES-VOICE-007
  async findNameKeyedViewerByDisplay(name: string): Promise<ViewerRow | undefined> {
    const { rows } = await this.query<ViewerSql>(
      `SELECT ${VIEWER_COLS} FROM viewers WHERE lower(display) = lower($1) AND ${NAME_KEYED_VIEWER} ORDER BY last_seen DESC, user_key COLLATE "C" LIMIT 1`,
      [name],
    );
    return rows[0] && this.toViewer(rows[0]);
  }

  // @spec MEM-VWR-VOICE-001
  async touchSpeaker(speakerId: string, display: string): Promise<ViewerRow> {
    const id = checkedDiscordId(speakerId);
    const linked = await this.query<{ user_key: string }>(
      "UPDATE viewer_links SET discord_display = $2, updated_at = now() WHERE discord_id = $1 RETURNING user_key", [id, display]);
    if (linked.rows[0]) {
      const seen = await this.query<ViewerSql>(`UPDATE viewers SET last_seen = now() WHERE user_key = $1 RETURNING ${VIEWER_COLS}`, [linked.rows[0].user_key]);
      if (seen.rows[0]) return this.toViewer(seen.rows[0]);
    }
    const { rows } = await this.query<ViewerSql>(
      `INSERT INTO viewers (user_key, display, msg_count) VALUES ($1,$2,0)
       ON CONFLICT (user_key) DO UPDATE SET display = EXCLUDED.display, last_seen = now()
       RETURNING ${VIEWER_COLS}`,
      [voiceKey(id), display],
    );
    return this.toViewer(rows[0]!);
  }

  // @spec MEM-VWR-VOICE-005
  async linkDiscord(discordId: string, target: string): Promise<LinkResult | undefined> {
    const id = checkedDiscordId(discordId);
    const want = target.trim();
    const voice = voiceKey(id);
    return this.tx(async (q) => {
      const byKey = await q<ViewerSql>(`SELECT ${VIEWER_COLS} FROM viewers WHERE user_key = $1 AND ${READABLE_VIEWER}`, [want]);
      const found = byKey.rows[0] ?? (await q<ViewerSql>(
        `SELECT ${VIEWER_COLS} FROM viewers WHERE lower(display) = lower($1) AND ${READABLE_VIEWER} ORDER BY last_seen DESC, user_key LIMIT 1`, [want])).rows[0];
      if (!found || isVoiceKey(found.user_key)) return undefined;
      const voiceRow = (await q<{ display: string }>("SELECT display FROM viewers WHERE user_key = $1", [voice])).rows[0];
      let moved = 0;
      if (voiceRow) {
        const m = await q(
          "UPDATE viewer_notes SET user_key = $1, dirty = true, version = version + 1 WHERE user_key = $2", [found.user_key, voice]);
        moved = m.rowCount ?? 0;
        await q("UPDATE viewer_note_deletions SET user_key = $1 WHERE user_key = $2", [found.user_key, voice]);
        await q("DELETE FROM viewers WHERE user_key = $1", [voice]);
      }
      await q(
        `INSERT INTO viewer_links (discord_id, user_key, discord_display) VALUES ($1,$2,$3)
         ON CONFLICT (discord_id) DO UPDATE SET user_key = EXCLUDED.user_key,
           discord_display = COALESCE(EXCLUDED.discord_display, viewer_links.discord_display), updated_at = now()`,
        [id, found.user_key, voiceRow?.display ?? null],
      );
      return { viewer: this.toViewer(found), moved };
    });
  }

  // @spec MEM-VWR-VOICE-006
  async unlinkDiscord(discordId: string): Promise<boolean> {
    const res = await this.query("DELETE FROM viewer_links WHERE discord_id = $1", [discordId.toLowerCase()]);
    return (res.rowCount ?? 0) > 0;
  }

  async listLinks(userKey: string): Promise<LinkRow[]> {
    const { rows } = await this.query<{ discord_id: string; discord_display: string | null }>(
      "SELECT discord_id, discord_display FROM viewer_links WHERE user_key = $1 ORDER BY updated_at, discord_id", [userKey]);
    return rows.map((r) => ({ discordId: r.discord_id, discordDisplay: r.discord_display }));
  }

  // @spec MEM-NOTES-CAPTURE-011, MEM-VWR-REG-004
  async ensureViewer(userKey: string, display: string): Promise<ViewerRow> {
    const key = userKey;
    const existing = await this.getViewer(key);
    if (existing) return existing;
    const claimed = await this.query<ViewerSql>(
      `UPDATE viewers SET user_key = $1, display = $2, placeholder = false
        WHERE user_key = (SELECT p.user_key FROM viewers p
                           WHERE p.placeholder AND lower(p.display) = lower($2)
                             AND NOT EXISTS (SELECT 1 FROM viewers e WHERE e.user_key = $1)
                           ORDER BY p.last_seen DESC LIMIT 1)
        RETURNING ${VIEWER_COLS}`,
      [key, display],
    );
    if (claimed.rows.length) return this.toViewer(claimed.rows[0]!);
    const { rows } = await this.query<ViewerSql>(
      `INSERT INTO viewers (user_key, display, msg_count) VALUES ($1,$2,0)
       ON CONFLICT (user_key) DO UPDATE SET display = viewers.display
       RETURNING ${VIEWER_COLS}`,
      [key, display],
    );
    return this.toViewer(rows[0]!);
  }

  // @spec MEM-NOTES-CAPTURE-005
  async embedText(text: string): Promise<number[]> {
    return this.llm.embed(text);
  }

  // @spec MEM-VWR-REG-001, MEM-VWR-REG-003
  async setRegular(keyOrName: string, regular: boolean): Promise<ViewerRow | undefined> {
    const updated = await this.query<ViewerSql>(
      `UPDATE viewers SET regular_manual = $2
        WHERE user_key = COALESCE((SELECT user_key FROM viewers WHERE user_key = $1 AND ${READABLE_VIEWER}),
                                  (SELECT user_key FROM viewers WHERE lower(display) = lower($1) AND ${READABLE_VIEWER} ORDER BY last_seen DESC LIMIT 1))
        RETURNING ${VIEWER_COLS}`,
      [keyOrName, regular],
    );
    if (updated.rows.length) return this.toViewer(updated.rows[0]!);
    if (!regular || looksLikeKey(keyOrName)) return undefined; // MEM-VWR-REG-006: an owner placeholder is named by a display name, never a key
    // MEM-VWR-REG-003: a placeholder keyed by the lower-cased name.
    const key = keyOrName.toLowerCase();
    const { rows } = await this.query<ViewerSql>(
      `INSERT INTO viewers (user_key, display, msg_count, regular_manual, placeholder) VALUES ($1,$2,0,true,true)
       ON CONFLICT (user_key) DO UPDATE SET regular_manual = true
       RETURNING ${VIEWER_COLS}`,
      [key, keyOrName],
    );
    return this.toViewer(rows[0]!);
  }

  private toViewer(r: ViewerSql): ViewerRow {
    return {
      key: r.user_key, display: r.display, msgCount: r.msg_count, regularManual: r.regular_manual, isSub: r.is_sub,
      placeholder: r.placeholder, firstSeen: r.first_seen, lastSeen: r.last_seen,
      regular: r.regular_manual || r.msg_count > this.cfg.regular_messages,
    };
  }

  /** Run `fn` in a transaction on one pooled connection; every statement still reports to `onQuery`. */
  private async tx<R>(fn: (q: <T extends pg.QueryResultRow = pg.QueryResultRow>(sql: string, params?: unknown[]) => Promise<pg.QueryResult<T>>) => Promise<R>): Promise<R> {
    const client = await this.pool.connect();
    const q = <T extends pg.QueryResultRow = pg.QueryResultRow>(sql: string, params?: unknown[]) => this.run(() => client.query<T>(sql, params)) as Promise<pg.QueryResult<T>>;
    try {
      await q("BEGIN");
      const out = await fn(q);
      await q("COMMIT");
      return out;
    } catch (err) {
      await q("ROLLBACK").catch(() => {});
      throw err;
    } finally {
      client.release();
    }
  }

  // @spec MEM-NOTES-NOTE-001, MEM-NOTES-NOTE-004, MEM-NOTES-NOTE-010
  async insertNote(n: NewNote): Promise<NoteRow> {
    const text = n.text.trim();
    const embedding = toVector(n.embedding ?? await this.llm.embed(text));
    const { rows } = await this.query<NoteSql>(
      `INSERT INTO viewer_notes (user_key, layer, category, text, hint, strength, strength_at, mentions, dirty, version, embedding)
       VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,1,$10)
       RETURNING ${NOTE_COLS}`,
      [
        n.userKey, n.layer ?? "recent", n.category, text, withDefaultHint(n.category, n.hint) ?? null,
        clamp01(n.strength ?? 1), new Date(this.clock()), n.mentions ?? 1, n.dirty ?? true, embedding,
      ],
    );
    return toNote(rows[0]!);
  }

  // @spec MEM-NOTES-NOTE-004, MEM-NOTES-NOTE-005
  async reinforceNote(id: number): Promise<NoteRow | undefined> {
    return this.tx(async (q) => {
      const { rows } = await q<NoteSql>(`SELECT ${NOTE_COLS} FROM viewer_notes WHERE id = $1 FOR UPDATE`, [id]);
      if (!rows[0]) return undefined;
      const n = toNote(rows[0]);
      const now = new Date(this.clock());
      const strength = reinforcedStrength(effectiveStrength(n, now, this.cfg.notes), this.cfg.notes);
      const out = await q<NoteSql>(
        `UPDATE viewer_notes SET strength = $2, strength_at = $3, mentions = mentions + 1, dirty = true, version = version + 1
          WHERE id = $1 RETURNING ${NOTE_COLS}`,
        [id, strength, now],
      );
      return toNote(out.rows[0]!);
    });
  }

  async listNotes(userKey: string): Promise<NoteRow[]> {
    const { rows } = await this.query<NoteSql>(`SELECT ${NOTE_COLS} FROM viewer_notes WHERE user_key = $1 ORDER BY id`, [userKey]);
    return rows.map(toNote);
  }

  // @spec MEM-NOTES-SURF-004
  async markSurfaced(noteIds: number[], at: Date): Promise<void> {
    if (!noteIds.length) return;
    await this.query("UPDATE viewer_notes SET last_surfaced_at = $2 WHERE id = ANY($1::bigint[])", [noteIds, at]);
  }

  async listDeletions(userKey: string): Promise<DeletionRow[]> {
    const { rows } = await this.query<DeletionSql>(
      `SELECT id, user_key, layer, category, text, hint, strength, reason, deleted_at, embedding::text AS embedding
         FROM viewer_note_deletions WHERE user_key = $1 ORDER BY id`,
      [userKey],
    );
    return rows.map((r) => ({
      id: Number(r.id), userKey: r.user_key, layer: r.layer, category: r.category, text: r.text, hint: r.hint,
      strength: r.strength, reason: r.reason, deletedAt: r.deleted_at, embedding: parseVector(r.embedding),
    }));
  }

  async deleteNote(id: number, reason?: string): Promise<boolean> {
    return this.tx(async (q) => {
      const { rows } = await q<NoteSql>(`SELECT ${NOTE_COLS} FROM viewer_notes WHERE id = $1 FOR UPDATE`, [id]);
      if (!rows[0]) return false;
      const n = toNote(rows[0]);
      await q("DELETE FROM viewer_notes WHERE id = $1", [id]);
      await q(
        `INSERT INTO viewer_note_deletions (user_key, layer, category, text, hint, strength, reason, deleted_at, embedding)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)`,
        [n.userKey, n.layer, n.category, n.text, n.hint, effectiveStrength(n, this.clock(), this.cfg.notes), reason?.trim() || null, new Date(this.clock()), toVector(n.embedding)],
      );
      return true;
    });
  }

  // @spec MEM-NOTES-ADMIN-001
  async listViewers(opts: { query?: string; limit?: number } = {}): Promise<ViewerSummary[]> {
    const q = opts.query?.trim();
    const { rows } = await this.query<ViewerSql & { note_count: number }>(
      `SELECT ${VIEWER_COLS.split(", ").map((c) => `v.${c}`).join(", ")}, (SELECT count(*)::int FROM viewer_notes n WHERE n.user_key = v.user_key) AS note_count
         FROM viewers v
        WHERE ($1::text IS NULL OR strpos(lower(v.display), lower($1)) > 0) AND ${READABLE_VIEWER_V}
        ORDER BY v.last_seen DESC, v.user_key
        LIMIT $2`,
      [q ? q : null, opts.limit ?? 500],
    );
    return rows.map((r) => ({ ...this.toViewer(r), noteCount: r.note_count }));
  }

  // @spec MEM-NOTES-ADMIN-004, MEM-NOTES-NOTE-004
  async restoreDeletion(id: number): Promise<NoteRow | undefined> {
    return this.tx(async (q) => {
      const { rows } = await q<DeletionSql>(
        `SELECT id, user_key, layer, category, text, hint, strength, reason, deleted_at, embedding::text AS embedding
           FROM viewer_note_deletions WHERE id = $1 FOR UPDATE`, [id]);
      const d = rows[0];
      if (!d) return undefined;
      const out = await q<NoteSql>(
        `INSERT INTO viewer_notes (user_key, layer, category, text, hint, strength, strength_at, mentions, dirty, version, embedding)
         VALUES ($1,$2,$3,$4,$5,$6,$7,1,false,1,$8::vector)
         RETURNING ${NOTE_COLS}`,
        [d.user_key, d.layer, d.category, d.text, d.hint, clamp01(d.strength), new Date(this.clock()), d.embedding],
      );
      await q("DELETE FROM viewer_note_deletions WHERE id = $1", [id]);
      return toNote(out.rows[0]!);
    });
  }

  // @spec MEM-NOTES-ADMIN-005
  async clearNotes(userKey: string, reason?: string): Promise<number> {
    return this.tx(async (q) => {
      const { rows } = await q<NoteSql>(`SELECT ${NOTE_COLS} FROM viewer_notes WHERE user_key = $1 ORDER BY id FOR UPDATE`, [userKey]);
      for (const r of rows) {
        const n = toNote(r);
        await q("DELETE FROM viewer_notes WHERE id = $1", [n.id]);
        await q(
          `INSERT INTO viewer_note_deletions (user_key, layer, category, text, hint, strength, reason, deleted_at, embedding)
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)`,
          [n.userKey, n.layer, n.category, n.text, n.hint, effectiveStrength(n, this.clock(), this.cfg.notes), reason?.trim() || null, new Date(this.clock()), toVector(n.embedding)],
        );
      }
      return rows.length;
    });
  }

  async dirtyNoteCount(): Promise<number> {
    const { rows } = await this.query<{ n: number }>("SELECT count(*)::int AS n FROM viewer_notes WHERE dirty");
    return rows[0]?.n ?? 0;
  }

  async dirtyViewerKeys(): Promise<string[]> {
    const { rows } = await this.query<{ user_key: string }>("SELECT DISTINCT user_key FROM viewer_notes WHERE dirty ORDER BY user_key");
    return rows.map((r) => r.user_key);
  }

  // @spec MEM-NOTES-CONSOL-007, MEM-NOTES-CONSOL-008, MEM-NOTES-NOTE-004
  async commitViewer(userKey: string, ops: NoteOp[]): Promise<void> {
    const key = userKey;
    // Rewritten text needs a new embedding; embed before the transaction so no connection waits on the model.
    const embeddings = new Map<number, string>();
    for (const op of ops) if (op.kind === "update" && op.set.text !== undefined) embeddings.set(op.id, toVector(await this.llm.embed(op.set.text.trim())));
    await this.tx(async (q) => {
      const { rows } = await q<{ id: number | string; version: number; category: Category; hint: string | null }>(
        "SELECT id, version, category, hint FROM viewer_notes WHERE user_key = $1 FOR UPDATE", [key]);
      const current = new Map(rows.map((r) => [Number(r.id), r]));
      const fresh = (id: number, version: number) => current.get(id)?.version === version;
      for (const op of ops) {
        if (!fresh(op.id, op.version)) continue; // changed or deleted meanwhile: the newer state wins and the note stays dirty
        if (op.kind === "clean") {
          await q("UPDATE viewer_notes SET dirty = false WHERE id = $1 AND version = $2", [op.id, op.version]);
        } else if (op.kind === "delete") {
          await q("DELETE FROM viewer_notes WHERE id = $1 AND version = $2", [op.id, op.version]);
        } else {
          const members = op.absorb ?? [];
          if (!members.every((m) => fresh(m.id, m.version))) continue;
          const cur = current.get(op.id)!;
          const set = op.set;
          const category = set.category ?? cur.category;
          const hint = withDefaultHint(category, set.hint !== undefined ? set.hint : cur.hint) ?? null;
          await q(
            `UPDATE viewer_notes SET
               layer = COALESCE($3, layer), category = $4, text = COALESCE($5, text), hint = $6,
               strength = COALESCE($7, strength), strength_at = COALESCE($8, strength_at), mentions = COALESCE($9, mentions),
               embedding = COALESCE($10::vector, embedding), dirty = false, version = version + 1
             WHERE id = $1 AND version = $2`,
            [
              op.id, op.version, set.layer ?? null, category, set.text?.trim() ?? null, hint,
              set.strength === undefined ? null : clamp01(set.strength), set.strengthAt ?? null, set.mentions ?? null,
              embeddings.get(op.id) ?? null,
            ],
          );
          for (const m of members) await q("DELETE FROM viewer_notes WHERE id = $1 AND version = $2", [m.id, m.version]);
        }
      }
    });
  }

  // @spec MEM-NOTES-CONSOL-016
  async purgeSoftDeletions(olderThan: Date): Promise<number> {
    const res = await this.query("DELETE FROM viewer_note_deletions WHERE reason IS NULL AND deleted_at < $1", [olderThan]);
    return res.rowCount ?? 0;
  }

  // @spec MEM-NOTES-CONSOL-010
  /** A session-level advisory lock on one pooled connection: released on unlock, or by Postgres if the connection dies. */
  async withConsolidationLock<T>(fn: () => Promise<T>): Promise<{ ran: true; value: T } | { ran: false }> {
    const client = await this.pool.connect();
    const q = <R extends pg.QueryResultRow>(sql: string, params?: unknown[]) => this.run(() => client.query<R>(sql, params)) as Promise<pg.QueryResult<R>>;
    try {
      const { rows } = await q<{ locked: boolean }>("SELECT pg_try_advisory_lock($1) AS locked", [CONSOLIDATION_LOCK]);
      if (!rows[0]?.locked) return { ran: false };
      try { return { ran: true, value: await fn() }; }
      finally { await q("SELECT pg_advisory_unlock($1)", [CONSOLIDATION_LOCK]).catch(() => {}); }
    } finally {
      client.release();
    }
  }

  // @spec MEM-RT-STORE-003, MEM-REFLECT-008
  async recentSince(after: ReflectCursor, limit = 400): Promise<Memory[]> {
    const { rows } = await this.query<Memory>(
      `SELECT id, ts, kind, who, text, to_char(ts AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS "tsText"
         FROM memories WHERE (ts, id) > ($1::timestamptz, $2) ORDER BY ts, id LIMIT $3`,
      [after.ts, after.id, limit],
    );
    return rows;
  }

  // @spec MEM-RT-STORE-003
  async getMeta(k: string): Promise<string | undefined> {
    const { rows } = await this.query<{ v: string }>("SELECT v FROM meta WHERE k=$1", [k]);
    return rows[0]?.v;
  }
  async setMeta(k: string, v: string): Promise<void> {
    await this.query("INSERT INTO meta (k,v) VALUES ($1,$2) ON CONFLICT (k) DO UPDATE SET v=EXCLUDED.v", [k, v]);
  }

  async close(): Promise<void> {
    await this.pool.end();
  }
}

function toVector(v: number[]): string {
  return `[${v.join(",")}]`;
}

/** pgvector's text form is `[a,b,...]`, which is valid JSON. */
function parseVector(text: string | null): number[] {
  return text ? (JSON.parse(text) as number[]) : [];
}

/** Arbitrary constant naming the consolidation advisory lock. */
/** Tables with an embedding column and the query for rows still lacking a new vector; the text embedded matches the write path. */
const REEMBED_TABLES = [
  { name: "memories", select: "SELECT id, who, text FROM memories WHERE embedding_new IS NULL ORDER BY id LIMIT 100" },
  { name: "viewer_notes", select: "SELECT id, text FROM viewer_notes WHERE embedding_new IS NULL ORDER BY id LIMIT 100" },
  { name: "viewer_note_deletions", select: "SELECT id, text FROM viewer_note_deletions WHERE embedding_new IS NULL ORDER BY id LIMIT 100" },
] as const;

const CONSOLIDATION_LOCK = 7_431_900_601;

const VIEWER_COLS = "user_key, display, msg_count, regular_manual, is_sub, placeholder, first_seen, last_seen";
/** MEM-VWR-VIEWER-011: the rows a lookup may read (see `isReadableViewer` in notes.ts). */
const READABLE_VIEWER = "(placeholder OR user_key ~ '^[^:]+:(id|name):' OR user_key LIKE 'discord:%')";
const READABLE_VIEWER_V = "(v.placeholder OR v.user_key ~ '^[^:]+:(id|name):' OR v.user_key LIKE 'discord:%')";
/** MEM-NOTES-SURF-006: the rows a no-platform notes entry may reach, the name-keyed ones (`isNameKeyed` in notes.ts). */
const NAME_KEYED_VIEWER = "(placeholder OR user_key ~ '^[^:]+:name:')";

interface MemoryRow {
  id: number;
  ts: Date;
  kind: MemoryKind;
  who: string;
  text: string;
  platform: ChatPlatform | null;
  user_id: string | null;
  message_id: string | null;
  similarity?: number;
}

/** A recalled row with its chat ids, and no id key at all when the row has none (MEM-EPI-WRITE-009). */
function memoryFromRow(r: MemoryRow): Memory {
  const { platform, user_id, message_id, ...rest } = r;
  return { ...rest, ...(platform ? { platform } : {}), ...(user_id ? { userId: user_id } : {}), ...(message_id ? { messageId: message_id } : {}) };
}
interface ViewerSql {
  user_key: string; display: string; msg_count: number; regular_manual: boolean; is_sub: boolean; placeholder: boolean;
  first_seen: Date; last_seen: Date;
}

const NOTE_COLS = "id, user_key, layer, category, text, hint, strength, strength_at, mentions, dirty, version, created_at, last_surfaced_at, embedding::text AS embedding";
interface NoteSql {
  id: number | string; user_key: string; layer: Layer; category: Category; text: string; hint: string | null; strength: number;
  strength_at: Date; mentions: number; dirty: boolean; version: number; created_at: Date; last_surfaced_at: Date | null; embedding: string | null;
}
interface DeletionSql {
  id: number | string; user_key: string; layer: Layer; category: Category; text: string; hint: string | null; strength: number;
  reason: string | null; deleted_at: Date; embedding: string | null;
}
function toNote(r: NoteSql): NoteRow {
  return {
    id: Number(r.id), userKey: r.user_key, layer: r.layer, category: r.category, text: r.text, hint: r.hint, strength: r.strength,
    strengthAt: r.strength_at, mentions: r.mentions, dirty: r.dirty, version: r.version, createdAt: r.created_at,
    lastSurfacedAt: r.last_surfaced_at, embedding: parseVector(r.embedding),
  };
}
