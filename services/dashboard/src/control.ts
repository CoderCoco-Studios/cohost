import {
  ComposeRuntime, ServiceController, isLoopback, loadControlConfig, LOOPBACK_BIND,
  type ControlConfig, type GroupResetter, type LifecycleRecord, type Runtime,
} from "@cohost/control";
import type { Publisher } from "@cohost/bus";
import { findWorkspaceRoot, type Logger } from "@cohost/config";
import type { DashboardDeps } from "./routes.js";
import type { Gate } from "./access.js";
import type { DashboardFlags } from "./args.js";

export interface ControlSetup {
  /** Pass to createDashboardHandler: the one lock and the service controller. */
  control: DashboardDeps["control"];
  /** The full-surface listener's address (DASH-SRV-CTRL-003). */
  bind: string;
}

/** The start flags the control setup reads (DASH-SRV-CTRL-012): the full-surface address and advanced control. */
export type ControlFlags = Partial<Pick<DashboardFlags, "host" | "advanced">>;

/**
 * The full-surface address (`--host`, else loopback) and the control configuration (`--advanced`), shared by normal mode and
 * config recovery mode. No environment variable and no setting is read, and no control token: the gate checks a bearer against
 * the settings store's verifier (DASH-SRV-CTRL-011).
 */
// @spec DASH-SRV-CTRL-003, DASH-SRV-CTRL-008
export function fullSurfaceBind(flags: ControlFlags): { bind: string; cfg: ControlConfig } {
  return { bind: flags.host ?? LOOPBACK_BIND, cfg: loadControlConfig({ advanced: flags.advanced === true }) };
}

// @spec DASH-SRV-CTRL-001, DASH-SRV-CTRL-003, DASH-SRV-CTRL-008, CTRL-STACK-001
/**
 * Builds the controller from the start flags, on every run: no flag switches the stack and lifecycle routes off. `gate` is the
 * one lock over the settings store. `runtime` can be injected for tests.
 */
export function setupControl(
  flags: ControlFlags,
  bus: Publisher & GroupResetter,
  log: Logger,
  gate: Gate,
  runtime?: Runtime,
): ControlSetup {
  const { bind, cfg } = fullSurfaceBind(flags);
  if (!isLoopback(bind)) log.warn({ bind }, "the dashboard is bound to a non-loopback address: the control token and the session cookie travel in cleartext over plain HTTP; use it on a network you trust, or reach it through an SSH tunnel");
  if (cfg.advanced) log.warn("--advanced: redis/postgres can be stopped from the dashboard");
  const rt = runtime ?? new ComposeRuntime({ cwd: findWorkspaceRoot() ?? process.cwd(), warn: (msg) => log.warn(msg) });
  const controller = new ServiceController({
    runtime: rt,
    groups: bus,
    by: "dashboard",
    advanced: cfg.advanced,
    // @spec DASH-SRV-SVC-004
    audit: async (rec: LifecycleRecord) => {
      try { await bus.publish("service.lifecycle", rec); } catch (err) { log.warn({ err, rec }, "could not publish service.lifecycle"); }
    },
  });
  log.info({ runtime: rt.name, bind }, "service control ready");
  return { control: { gate, runtime: rt.name, advanced: cfg.advanced, controller }, bind };
}
