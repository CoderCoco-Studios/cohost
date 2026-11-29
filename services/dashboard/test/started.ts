// A rig's check that the dashboard it started is the one listening: when a listener cannot bind, `startListeners` calls
// the rig's `exit(1)` and the start still resolves, so without this check the test's requests reach whatever server holds
// the port and fail with a misleading status.

/** Throws, naming the fatal log lines, when the dashboard called `exit` during its start. */
export function assertStarted(exits: readonly number[], lines: readonly { level: string; msg?: unknown }[]): void {
  if (exits.length === 0) return;
  const why = lines.filter((l) => l.level === "fatal").map((l) => String(l.msg)).join("; ");
  throw new Error(`the dashboard exited ${exits.join(",")} during start, so a request would reach another server: ${why || "no fatal line"}`);
}
