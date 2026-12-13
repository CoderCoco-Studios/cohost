/**
 * The one argument of ears' own: `--http-host <address>` (or `--http-host=<address>`), the address the audio listener binds in
 * place of the stored `ears.http.host`. The Compose file gives `0.0.0.0`, so the container's listener is reachable through the
 * port Compose publishes on the host's loopback; a host-run ears is given none and binds the stored address. Every other
 * argument is left unread (`--config-dir` is `@cohost/config`'s).
 */
// @spec EARS-CAP-013
export function httpHostArg(args: readonly string[]): string | undefined {
  let host: string | undefined;
  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;
    let value: string | undefined;
    if (a === "--http-host") value = args[++i] ?? "";
    else if (a.startsWith("--http-host=")) value = a.slice("--http-host=".length);
    else continue;
    if (value === "" || value.startsWith("--")) throw new Error("--http-host needs an address, such as --http-host 0.0.0.0");
    host = value;
  }
  return host;
}
