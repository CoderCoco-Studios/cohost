import type { Access } from "./access";
import type { SinkReport } from "./audio";
import type { ControlInfo, ServiceHealth, StackActionKind, StackSnapshot, TokenKind, UnitDescriptor } from "./types";

/**
 * The result of every request, whatever the route answers. Failures carry the HTTP status (0 for a network error) and the
 * server's `detail`, taken from a JSON `{detail}` body or the plain-text body, so a screen shows one shape (DASH-SHELL-UI-015).
 */
export type ApiResult<T> =
  | { ok: true; status: number; data: T; /** The response headers, when the request asked for them (`keepHeaders`). */ headers?: Headers }
  | { ok: false; status: number; detail: string; /** The parsed JSON body when the server sent one (`issues`, `problems`, ...). */ data?: unknown; /** The operator cancelled the Access dialog. */ locked?: boolean; network?: boolean };

export interface RequestOptions {
  /** Which token the route takes: `control` for every gated route. A read sends none. */
  auth?: TokenKind;
  /** What is waiting, named in the Access dialog when the request is answered 401 ("Restart voice"). */
  action?: string;
  /**
   * Send exactly this bearer token, never prompting and never touching the stored one: the Access dialog uses it to check
   * a token the operator typed before it is stored (DASH-SHELL-ACC-004). Without `auth` a 401 is returned as it is.
   */
  token?: string;
  /** Content type of a raw body (an uploaded image or audio file); a JSON or text body sets its own. */
  contentType?: string;
  signal?: AbortSignal;
  /** Let the request outlive the page (the sink's unload report, DASH-SAY-UI-051). */
  keepalive?: boolean;
  /** Return the response headers with a success (a download's `content-disposition`, DASH-HOST-UI-074). */
  keepHeaders?: boolean;
}

export interface Api {
  request<T = unknown>(method: string, path: string, body?: unknown, opts?: RequestOptions): Promise<ApiResult<T>>;
  get<T = unknown>(path: string, opts?: RequestOptions): Promise<ApiResult<T>>;
  post<T = unknown>(path: string, body?: unknown, opts?: RequestOptions): Promise<ApiResult<T>>;
  put<T = unknown>(path: string, body?: unknown, opts?: RequestOptions): Promise<ApiResult<T>>;
  // Typed wrappers for the routes the shell and several screens share. Anything else goes through get/post/put.
  services(): Promise<ApiResult<{ services: ServiceHealth[] }>>;
  controlInfo(): Promise<ApiResult<ControlInfo>>;
  manifest(): Promise<ApiResult<{ units: UnitDescriptor[] }>>;
  stack(): Promise<ApiResult<StackSnapshot>>;
  /**
   * `POST /control`: mute, unmute, say, forget_context, pause, resume, reload_personality, set_routing. A `say` carries the
   * line id the page minted and is answered `202 {id}` (DASH-SAY-001); every other cmd `204`.
   */
  control(body: { cmd: string; id?: string; text?: string; target?: string; route?: string[]; voice?: string; speed?: number; preview?: true }, action: string): Promise<ApiResult<{ id: string } | undefined>>;
  /** `POST /services/:id/(start|stop|restart)`. */
  lifecycle(id: string, op: "start" | "stop" | "restart", body: { mode?: "resume" | "fresh"; isolated?: boolean } | undefined, action: string): Promise<ApiResult<{ ok: boolean; detail?: string }>>;
  /** `POST /stack/(launch|stop|restart|consolidate|rebuild|reembed|reflect)`. */
  stackAction(kind: StackActionKind, action: string): Promise<ApiResult<{ ok: true; action: StackActionKind }>>;
  /** `POST /helpers/:id/(start|stop)`, with no body (DASH-HOST-UI-082). */
  helper(id: string, op: "start" | "stop", action: string): Promise<ApiResult<{ ok: boolean; detail?: string }>>;
  /** `POST /sink`, the audio sink's playing/done report (no token). */
  sink(report: SinkReport, opts?: { keepalive?: boolean }): Promise<ApiResult<undefined>>;
}

export interface ApiDeps {
  fetch?: typeof fetch;
  access: Pick<Access, "getToken" | "lock" | "ask">;
}

const LOCKED = (status: number): ApiResult<never> => ({ ok: false, status, detail: "not done: locked", locked: true });

async function parse(res: Response): Promise<{ data?: unknown; detail?: string }> {
  if (res.status === 204 || res.status === 205) return {};
  const text = await res.text().catch(() => "");
  if ((res.headers.get("content-type") ?? "").includes("json") && text !== "") {
    try {
      const data = JSON.parse(text) as unknown;
      const detail = data && typeof data === "object" && typeof (data as { detail?: unknown }).detail === "string" ? (data as { detail: string }).detail : undefined;
      return { data, detail };
    } catch { /* fall through: treat as text */ }
  }
  return { data: text === "" ? undefined : text, detail: text };
}

/**
 * The one module every HTTP request goes through. It normalises the dashboard's mixed JSON and plain-text answers,
 * attaches the bearer token (header only), and turns a missing or rejected token into the shared "open the Access
 * dialog, then retry once" flow (DASH-SHELL-UI-006, DASH-SHELL-ACC-006, DASH-SHELL-ACC-012). Never throws: a network error is a result.
 */
// @spec DASH-SHELL-UI-006, DASH-SHELL-UI-015, DASH-SHELL-ACC-006, DASH-SHELL-ACC-012
export function createApi(deps: ApiDeps): Api {
  const doFetch: typeof fetch = deps.fetch ?? ((input, init) => globalThis.fetch(input, init));

  async function once<T>(method: string, path: string, body: unknown, opts: RequestOptions, token: string | undefined): Promise<ApiResult<T>> {
    const headers: Record<string, string> = {};
    let payload: BodyInit | undefined;
    if (body !== undefined) {
      if (typeof body === "string") { payload = body; headers["content-type"] = opts.contentType ?? "text/plain; charset=utf-8"; }
      else if (body instanceof Uint8Array || body instanceof Blob || body instanceof ArrayBuffer) { payload = body as BodyInit; if (opts.contentType) headers["content-type"] = opts.contentType; }
      else { payload = JSON.stringify(body); headers["content-type"] = "application/json"; }
    }
    if (token) headers.authorization = `Bearer ${token}`;
    let res: Response;
    try { res = await doFetch(path, { method, headers, body: payload, signal: opts.signal, keepalive: opts.keepalive }); }
    catch (err) { return { ok: false, status: 0, detail: err instanceof Error ? err.message : String(err), network: true }; }
    const { data, detail } = await parse(res);
    if (res.ok) return { ok: true, status: res.status, data: data as T, ...(opts.keepHeaders ? { headers: res.headers } : {}) };
    return { ok: false, status: res.status, detail: detail || res.statusText || `HTTP ${res.status}`, ...(data !== undefined && typeof data === "object" ? { data } : {}) };
  }

  async function request<T>(method: string, path: string, body?: unknown, opts: RequestOptions = {}): Promise<ApiResult<T>> {
    if (opts.token !== undefined) return once<T>(method, path, body, opts, opts.token);
    const kind = opts.auth;
    const action = opts.action ?? `${method} ${path}`;
    // A request goes out with the token the page holds, or without one: a browser opened through the unlock link carries its
    // session cookie, which stands in for the control token (DASH-SRV-CTRL-011), so only the server's 401 opens the Access dialog.
    const token = kind ? deps.access.getToken(kind) : undefined;
    const first = await once<T>(method, path, body, opts, token);
    if (first.ok || first.status !== 401 || !kind) return first;
    // A 401: the token was missing or wrong. A stored token the server rejects is cleared (the button shows Locked).
    const rejected = token !== undefined;
    if (rejected) deps.access.lock(kind);
    if (!(await deps.access.ask(kind, action, { rejected }))) return LOCKED(401);
    return once<T>(method, path, body, opts, deps.access.getToken(kind));
  }

  const api: Api = {
    request,
    get: (path, opts) => request("GET", path, undefined, opts),
    post: (path, body, opts) => request("POST", path, body, opts),
    put: (path, body, opts) => request("PUT", path, body, opts),
    services: () => request("GET", "/services"),
    controlInfo: () => request("GET", "/services/control"),
    manifest: () => request("GET", "/services/manifest"),
    stack: () => request("GET", "/stack"),
    control: (body, action) => request("POST", "/control", body, { auth: "control", action }),
    lifecycle: (id, op, body, action) => request("POST", `/services/${encodeURIComponent(id)}/${op}`, body, { auth: "control", action }),
    stackAction: (kind, action) => request("POST", `/stack/${kind}`, undefined, { auth: "control", action }),
    helper: (id, op, action) => request("POST", `/helpers/${encodeURIComponent(id)}/${op}`, undefined, { auth: "control", action }),
    sink: (report, opts) => request("POST", "/sink", report, { keepalive: opts?.keepalive }),
  };
  return api;
}
