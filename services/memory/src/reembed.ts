/**
 * reembed — run once after changing the embedder, with the memory service stopped: the app's Re-embed action runs the
 * `reembed` container (`node services/memory/dist/reembed.js`) and delivers the memory unit's credentials to it.
 *
 * Re-embeds every stored memory, viewer note and deletion record with the configured embedder and moves the vector
 * columns to its dimension, so a database the service refuses to start on ("memories table has vector(N)") becomes usable.
 * Text and every other column are untouched; an interrupted run leaves the old vectors serving and a rerun resumes.
 */
import { startOneShot } from "./oneshot.js";
import { createMemoryEmbedder, createStore } from "./backend.js";
import { runReembed } from "./reembed-run.js";

// @spec MEM-RT-START-007
const { log, cfg } = await startOneShot("reembed");
const store = createStore(cfg, createMemoryEmbedder(cfg), log);

// @spec MEM-RT-REEMBED-006
runReembed({ cfg, store, log })
  .catch((err) => { log.error({ err }, "reembed failed"); process.exitCode = 1; });
