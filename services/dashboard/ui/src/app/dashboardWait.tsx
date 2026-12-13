import { useEffect, useState } from "react";
import { Banner } from "../components/Banner";
import { PageHeading } from "../components/PageHeading";

/** Where the page is: the parts the wait for the normal dashboard compares and builds addresses from. */
export interface PageLocation { protocol: string; hostname: string; port: string }

/** What a screen that waits for the normal dashboard is given; a test replaces each. */
export interface WaitDeps {
  reload?: () => void;
  navigate?: (url: string) => void;
  /** Resolves when anything answers at `url` (an opaque answer is enough), rejects on a network error. */
  probe?: (url: string) => Promise<void>;
  here?: PageLocation;
  pollMs?: number;
}

const defaultReload = (): void => location.reload();
const defaultNavigate = (url: string): void => location.assign(url);
const defaultProbe = async (url: string): Promise<void> => { await fetch(url, { mode: "no-cors", cache: "no-store" }); };

/** Polls that fail before the screen names the address it is waiting for. */
export const WAIT_NOTICE_AFTER = 10;

/** The port the normal dashboard moves to, when the server says it moves; otherwise it comes up where the page is. */
export const movedTo = (r: { moved?: true; port?: number }): { port?: number } => (r.moved && r.port !== undefined ? { port: r.port } : {});

/**
 * The wait for the normal dashboard once a mode that comes before it has ended (DASH-HOST-RCV-015): while `waiting` is set,
 * on this origin until `up()` says the mode is over, then a reload; on a new port, until anything answers there, then a move
 * to it. Answers the address it waits for when the dashboard moves, the page's own, and how many polls have failed.
 */
// @spec DASH-HOST-RCV-015
export function useDashboardWait(waiting: { port?: number } | null, up: () => Promise<boolean>, deps: WaitDeps): { target: string | undefined; ownAddress: string; misses: number } {
  const { reload = defaultReload, navigate = defaultNavigate, probe = defaultProbe, here = location, pollMs = 1000 } = deps;
  const [misses, setMisses] = useState(0);
  const target = waiting?.port !== undefined ? `${here.protocol}//${here.hostname}:${waiting.port}/` : undefined;
  const ownAddress = `${here.protocol}//${here.hostname}${here.port ? `:${here.port}` : ""}/`;
  useEffect(() => {
    if (!waiting) return;
    let done = false;
    const id = setInterval(() => {
      const tick = target ? probe(`${target}health`).then(() => true, () => false) : up();
      void tick.then((ok) => {
        if (done) return;
        if (!ok) { setMisses((m) => m + 1); return; }
        done = true;
        clearInterval(id);
        if (target) navigate(target); else reload();
      });
    }, pollMs);
    return () => { done = true; clearInterval(id); };
  }, [waiting, target, up, reload, navigate, probe, pollMs]);
  return { target, ownAddress, misses };
}

/** What the page shows while it waits for the normal dashboard: where it comes up, and after a while the address to open by hand. */
export function DashboardWait({ heading, title, target, ownAddress, misses }: { heading: string; title: string; target: string | undefined; ownAddress: string; misses: number }) {
  return (
    <main id="main" className="page" tabIndex={-1}>
      <PageHeading>{heading}</PageHeading>
      <Banner tone="ok" title={title}>
        {target ? (
          <span>The saved settings move the dashboard to a new address: <a href={target}>{target}</a>. This page goes there as soon as it answers; the link works too once it is up.</span>
        ) : "The page reloads as soon as the dashboard is up."}
      </Banner>
      {misses >= WAIT_NOTICE_AFTER ? <Banner tone="warn">Still waiting for the dashboard at {target ?? ownAddress}. Check the terminal it runs in; you can open that address yourself once it is up.</Banner> : null}
    </main>
  );
}
