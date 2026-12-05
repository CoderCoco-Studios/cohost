# Arrow: tools

The tool service: MCP servers over Streamable HTTP added from the dashboard, four built-in tools (stream info, memory lookup, clock, timers), the owner's per-tool marks, who can cause a call, per-call timeouts, the timer that comes due as a reminder for salience, and a mock mode.

## Status

**PARTIAL.** `tools-specs.md` holds 141 specs: 141 `[x]`, 0 `[ ]`, 0 `[D]`. The `tools` service is built (`services/tools`): catalog, call pipeline, confirmation, mock mode and test injection. The MCP client (`services/tools/src/mcp.ts`) is built and tested against in-process fake servers; no real MCP server has been run against the service. The four built-in tools (`services/tools/src/builtin/`) are built and tested with injected clocks, a scripted `fetch` and a fake bus; no live Twitch, YouTube or memory run has been made.

The `tools` unit is in the control-plane manifest (twelve application services), in `docker-compose.yml` (no profile, least privilege: DEPLOY-COMPOSE-026) and in the root `tsconfig.json`. `POST /inject/text` accepts the tools text input as `as: "tool"` at the service level.

## References

### HLD
- docs/high-level-design.md (System Design: Tool use; Key Design Decisions: Tool runtime; tenets 1, 3, 4, 6, 8, 13)

### LLD
- docs/intent/tools/tools-design.md

### EARS
- docs/intent/tools/tools-specs.md (141 specs, prefix `TOOL`: 141 `[x]`, 0 `[ ]`, 0 `[D]`)

### Code and tests
- services/tools/src/ (catalog.ts, calls.ts, mcp.ts, mock.ts, health.ts, main.ts, source.ts, builtin/); tests under services/tools/test/ (mcp-session, mcp-auth, mcp-calls, with mcp-server.ts as the fake server; builtin-clock, builtin-stream, builtin-memory, builtin-timer, builtin-catalog, with builtin-helpers.ts)

## Work Required

### Must Fix
None.

### Should Fix
- The live runs no test covers (#330): a real MCP server against the service, a timer reminder end to end, and `stream_info` against real Twitch and YouTube.
- An arrow audit pass: none has run on this segment.

### Nice to Have
None.
