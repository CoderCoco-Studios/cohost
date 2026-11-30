import { urls } from "./index.js";
import type { Config } from "./schema.js";
import { nativeEgressDestinations, nativeIsLanEntry, nativeOffLanHost } from "./native.js";

/** One destination private data is sent to: the service that sends it, what it is, and whether it leaves the LAN. */
export interface EgressEntry {
  service: "voice" | "ears" | "eyes" | "cortex" | "tools";
  /** `text` a prompt or line of speech, `audio` a clip sent to a transcriber, `frames` a screenshot. */
  data: "text" | "audio" | "frames";
  /** The engine or provider the entry is for (`kokoro`, `speaches`, `ollama`, `openai` ...). */
  engine: string;
  /** The host name or address without a port and without URL brackets; absent for a hosted provider. */
  host?: string;
  /** The provider's name, for a hosted provider with no host of its own (`anthropic`, `bedrock`). */
  hosted?: string;
  offLan: boolean;
}

/**
 * Whether one `network.lan` entry is well formed (CFG-SCH-071): a host name, a single IPv4 or IPv6 address, a dot suffix such as
 * `.ts.net`, or a CIDR range.
 */
// @spec CFG-SCH-071
export function isLanEntry(entry: string): boolean {
  return nativeIsLanEntry(entry);
}

/**
 * Whether a host lies off the LAN (CFG-EGR-008 to CFG-EGR-012). `network.lan` entries win: an exact host, a dot suffix or a
 * range that contains the address makes it on the LAN. Otherwise the host is judged by its form alone and never resolved.
 */
// @spec CFG-EGR-008, CFG-EGR-009, CFG-EGR-010, CFG-EGR-011, CFG-EGR-012
export function offLanHost(host: string, lan: readonly string[]): boolean {
  return nativeOffLanHost(host, lan);
}

/** The sections a configuration may hold, which `egressDestinations` reads when the configuration holds them. */
const EGRESS_SECTIONS = ["network", "voice", "ears", "llm", "vision", "tools"] as const;

/**
 * Every destination the configured engines send private data to (CFG-EGR-001 to CFG-EGR-016): voice text, ears audio, eyes
 * frames and cortex text. A stub engine, the mock chat provider and a blank server value give no entry. A hosted provider
 * (anthropic, bedrock) has no host, only its name, and is off the LAN. A unit's configuration holds only the sections its
 * projection declares (CFG-LOAD-001): a destination whose section the configuration does not hold is left out, so each unit
 * learns its own destinations without reading another unit's settings.
 */
// @spec CFG-EGR-001, CFG-EGR-002, CFG-EGR-003, CFG-EGR-004, CFG-EGR-005, CFG-EGR-006, CFG-EGR-007, CFG-EGR-013, CFG-EGR-014, CFG-EGR-015, CFG-EGR-016
export function egressDestinations(config: Config): EgressEntry[] {
  // Reading a section the configuration does not hold throws (the loader's guard): such a section is left out of what the crate sees.
  const held: Record<string, unknown> = {};
  for (const name of EGRESS_SECTIONS) {
    try { const section = (config as unknown as Record<string, unknown>)[name]; if (section !== undefined) held[name] = section; } catch { /* not this unit's section */ }
  }
  return nativeEgressDestinations(held, { tts: urls.tts(), stt: urls.stt(), ollama: urls.ollama() }) as EgressEntry[];
}
