import { memo, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useStale } from "../../app/connection";
import { useRuntime } from "../../app/providers";
import { Button } from "../../components/Button";
import { SegmentedGroup } from "../../components/SegmentedGroup";
import { EmptyState, LoadingState } from "../../components/StateBlocks";
import { useFeed } from "../../state/hooks";
import type { FeedEvent } from "../../state/types";
import { FILTERS, inFilter, kindLabel, rowBadges, rowClass, rowExtras, rowText, rowTime, zoneAbbreviation, type FeedFilter } from "./feedRows";
import { inScope, plainLine, type FeedScope } from "./feedScope";
import { lineIdOf } from "./flow";
import type { BodyModel } from "./model";

/** Rows that name a line carry a Follow button: a `brain.say` and the `voice.*` events (DASH-BODY-FLOW-020). */
const FOLLOWED = new Set(["brain.say", "voice.utterance", "voice.playing", "voice.done", "voice.failed"]);

/** The log counts as at its end while it is within this many px of it (DASH-SHELL-UI-026). */
export const FOLLOW_SLACK_PX = 24;

/** Memoised: a new event re-renders only the new row, not the 300 already shown. `today` is the start of the page's day. */
// @spec DASH-SAY-UI-038, DASH-SAY-UI-041, DASH-SAY-UI-042, DASH-BODY-FLOW-011, DASH-BODY-FLOW-012, DASH-BODY-FLOW-020, DASH-BODY-023
const Row = memo(function Row({ ev, today, text, cut, plain, model, onFollow }: {
  ev: FeedEvent; today: number; text?: string; cut?: string; plain: boolean; model: BodyModel; onFollow: (line: string) => void;
}) {
  const label = kindLabel(ev.type);
  const t = rowTime(ev.ts, today);
  const badges = rowBadges(ev);
  const extra = rowExtras(ev);
  const line = lineIdOf(ev);
  return (
    <article className={`ev ${rowClass(ev.type)}`} aria-label={`${label}, ${ev.type}`} tabIndex={0} title="Enter or click: send its packet through the body again"
      onClick={() => model.redraw(ev)}
      onKeyDown={(e) => { if (e.key === "Enter" && e.target === e.currentTarget) { e.preventDefault(); model.redraw(ev); } }}
      onMouseEnter={() => model.hover(line ? { line } : { event: ev })} onMouseLeave={() => model.hover(undefined)}
      onFocus={(e) => { if (e.target === e.currentTarget) model.hover(line ? { line } : { event: ev }); }}
      onBlur={(e) => { if (e.target === e.currentTarget) model.hover(undefined); }}>
      <time dateTime={t.iso}>{t.date ? <><span className="ev-date">{t.date}</span>{" "}</> : null}{t.clock}</time>
      <span className="k" title={ev.type}>{label}</span>
      <p>{text ?? rowText(ev)}{extra.tag ? <>{" "}<span className="tag">{extra.tag}</span></> : null}{extra.because ? <>{" "}<span className="small muted">{`because: ${extra.because}`}</span></> : null}{cut ? <>{" "}<span className="small muted">{`cut: ${cut}`}</span></> : null}{badges.map((b) => <span key={b} className={`badge ${b === "remembered" ? "badge-mem" : "badge-inj"}`}>{b}</span>)}</p>
      {plain ? <span className="plain">{plainLine(ev)}</span> : null}
      {line && FOLLOWED.has(ev.type) ? <Button size="sm" variant="ghost" className="follow" aria-label={`Follow line ${line}`} onClick={(e) => { e.stopPropagation(); onFollow(line); }}>Follow</Button> : null}
    </article>
  );
});

/**
 * The Activity card: a filter (All, Conversation, Vision, System), a note that times are local with the zone, the follow
 * toggle, and the rows in a `role="log"` that keeps its last 300. It follows the newest row while its end is within 24 px,
 * stops when the operator scrolls further up and says "Jump to latest" while rows keep arriving (DASH-SHELL-UI-026), and is
 * `aria-busy` and dimmed while the socket is closed (DASH-SHELL-UI-001).
 */
// @spec DASH-SHELL-UI-001, DASH-SHELL-UI-002, DASH-SAY-UI-041, DASH-SHELL-UI-026, DASH-SHELL-UI-027, DASH-SHELL-UI-030, DASH-SHELL-A11Y-004, DASH-BODY-018, DASH-BODY-019, DASH-BODY-020, DASH-BODY-045
export function Feed({ scope, model, onFollow }: { scope: FeedScope; model: BodyModel; onFollow: (line: string) => void }) {
  const { now } = useRuntime();
  const events = useFeed((f) => f.events);
  const lines = useFeed((f) => f.lines);
  const loading = useFeed((f) => f.status === "connecting" && f.stoppedAt === undefined && f.events.length === 0);
  const stale = useStale();
  const [filter, setFilter] = useState<FeedFilter>("all");
  const [following, setFollowing] = useState(true);
  const logRef = useRef<HTMLDivElement>(null);
  const seenId = useRef<string | undefined>(undefined);
  const visible = useMemo(() => events.filter((e) => inScope(scope, e) && inFilter(filter, e.type)), [events, filter, scope]);
  const lastId = visible.at(-1)?.id;
  const clock = now();
  const today = new Date(clock).setHours(0, 0, 0, 0);

  // Rows after the last one the operator saw while following.
  const seenAt = seenId.current === undefined ? -1 : visible.findIndex((e) => e.id === seenId.current);
  const unseen = following ? 0 : visible.length - 1 - seenAt;

  useLayoutEffect(() => {
    const el = logRef.current;
    if (following) {
      seenId.current = lastId;
      if (el) el.scrollTop = el.scrollHeight;
    }
  }, [following, lastId, filter, loading]);

  const onScroll = () => {
    const el = logRef.current;
    if (!el) return;
    const atEnd = el.scrollHeight - el.scrollTop - el.clientHeight <= FOLLOW_SLACK_PX;
    if (atEnd !== following) setFollowing(atEnd);
  };
  const toggle = () => {
    if (following) { setFollowing(false); return; }
    setFollowing(true);
  };
  const filterLabel = FILTERS.find((f) => f.value === filter)!.label;
  const jump = !following && unseen > 0;

  return (
    <section className="card body-feed" aria-labelledby="body-feed-h">
      <div className="card-h">
        <h2 id="body-feed-h">Activity</h2>
        <SegmentedGroup legend="Show" name="feed-filter" value={filter} onChange={(v) => { setFilter(v as FeedFilter); setFollowing(true); }}
          options={FILTERS.map((f) => ({ value: f.value, label: f.label }))} />
        <span className="small muted grow">{`Times are local (${zoneAbbreviation(clock)}).`}</span>
        <Button size="sm" aria-pressed={jump ? undefined : following} onClick={toggle}>{jump ? "Jump to latest" : "Following latest"}</Button>
      </div>
      {loading ? <LoadingState label="Connecting to the feed…" /> : (
        <div ref={logRef} role="log" aria-label="Bus activity" aria-relevant="additions" tabIndex={0} onScroll={onScroll}
          className={`feed feed-scroll${stale.className ? ` ${stale.className}` : ""}`} aria-busy={stale["aria-busy"]}>
          {visible.length === 0 ? <EmptyState title={filter === "all" ? "No activity yet" : `No ${filterLabel.toLowerCase()} activity yet`}>Rows appear here as the co-host chats, sees, hears and speaks.</EmptyState> : null}
          {visible.map((ev) => <Row key={ev.id} ev={ev} today={today} plain={scope === "spine"} model={model} onFollow={onFollow}
            text={ev.type === "brain.say" ? lines[String((ev.data as { id?: unknown }).id)]?.text : undefined} cut={ev.type === "brain.say" ? lines[String((ev.data as { id?: unknown }).id)]?.cut : undefined} />)}
        </div>
      )}
    </section>
  );
}
