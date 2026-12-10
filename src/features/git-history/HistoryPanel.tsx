import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode } from "react";

import { HISTORY_PAGE_SIZE, sameEndpoint, useMainStore } from "../../app/store";
import { t } from "../../i18n/en-US";
import { formatDate, formatGitTime, formatNumber } from "../../i18n/format";
import type { Endpoint } from "../../types/generated/Endpoint";
import type { HistoryRowDto } from "../../types/generated/HistoryRowDto";
import type { RefEntry } from "../../types/generated/RefEntry";
import type { RefLabelDto } from "../../types/generated/RefLabelDto";
import { linesText } from "../architecture/interaction";
import { CommitDetailsDialog } from "./CommitDetailsDialog";
import { useCommitChanges, type CommitChangesEntry } from "./commitChanges";
import { GraphCell, ROW_HEIGHT } from "./GraphCell";
import { OpenWorktreeDialog } from "../worktrees/OpenWorktreeDialog";
import { SwitchDialog } from "./SwitchDialog";

const OVERSCAN = 12;
/** Pause before a hovered or focused commit's changes are asked for. */
const HOVER_DELAY_MS = 150;
/** Changed components named in a commit's tooltip. */
const TOOLTIP_COMPONENTS = 8;

function refEndpoint(ref: { kind: RefEntry["kind"]; refName: string }): Endpoint {
  return { kind: ref.kind, refName: ref.refName };
}

/** Selection handlers shared by every selectable Git point. */
function useSelectHandlers(endpoint: Endpoint, disabled = false) {
  const selectA = useMainStore((s) => s.selectA);
  const selectB = useMainStore((s) => s.selectB);
  return {
    onClick: (event: MouseEvent) => {
      event.stopPropagation();
      if (!disabled) void selectA(endpoint);
    },
    onContextMenu: (event: MouseEvent) => {
      // Secondary click selects B; it never opens a context menu.
      event.preventDefault();
      event.stopPropagation();
      if (!disabled) void selectB(endpoint);
    },
    onKeyDown: (event: KeyboardEvent) => {
      if (disabled) return;
      if (event.key === "Enter" && event.shiftKey) {
        event.preventDefault();
        event.stopPropagation();
        void selectB(endpoint);
      } else if (event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        event.stopPropagation();
        void selectA(endpoint);
      }
    },
  };
}

function AbMarkers({ endpoint }: { endpoint: Endpoint }) {
  const selection = useMainStore((s) => s.selection?.selection);
  if (!selection) return null;
  const isA = sameEndpoint(selection.a, endpoint);
  const isB = sameEndpoint(selection.b, endpoint);
  return (
    <>
      {isA ? (
        <span className="ab-marker ab-a" title={t.comparison.base}>
          A
        </span>
      ) : null}
      {isB ? (
        <span className="ab-marker ab-b" title={t.comparison.target}>
          B
        </span>
      ) : null}
    </>
  );
}

function PointRow({ endpoint, label, detail }: { endpoint: Endpoint; label: string; detail?: string }) {
  const handlers = useSelectHandlers(endpoint);
  return (
    <div className="point-row" role="button" tabIndex={0} title={t.history.selectHelp} {...handlers}>
      <span className="point-label">{label}</span>
      {detail ? <span className="muted small">{detail}</span> : null}
      <AbMarkers endpoint={endpoint} />
    </div>
  );
}

/** A row button that never selects the row it sits in. */
function RowButton({ label, onClick, children }: { label: string; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      className="icon-button row-menu"
      aria-label={label}
      title={label}
      onClick={(event) => {
        event.stopPropagation();
        onClick();
      }}
      onKeyDown={(event) => event.stopPropagation()}
      onContextMenu={(event) => event.stopPropagation()}
    >
      {children}
    </button>
  );
}

type WorktreeRequest = { commit: string; label: string };

function RefRow({
  entry,
  onSwitch,
  onWorktree,
}: {
  entry: RefEntry;
  onSwitch?: () => void;
  onWorktree: (request: WorktreeRequest) => void;
}) {
  const endpoint = refEndpoint(entry);
  const disabled = !entry.commit;
  const handlers = useSelectHandlers(endpoint, disabled);
  const upstream = entry.upstream;
  return (
    <div
      className={`point-row ref-row ${disabled ? "disabled" : ""}`}
      role="button"
      tabIndex={0}
      aria-disabled={disabled}
      title={disabled ? (entry.unsupportedReason ?? t.history.unsupportedRef) : `${entry.refName}\n${t.history.selectHelp}`}
      {...handlers}
    >
      <span className="point-label">{entry.shortName}</span>
      {entry.checkedOut ? <span className="chip subtle">{t.history.checkedOut}</span> : null}
      {upstream.state === "tracking" && (upstream.ahead > 0 || upstream.behind > 0) ? (
        <span className="muted small">
          {upstream.ahead > 0 ? `↑${upstream.ahead}` : ""} {upstream.behind > 0 ? `↓${upstream.behind}` : ""}
        </span>
      ) : null}
      {upstream.state === "gone" ? <span className="muted small">{t.history.upstreamGone}</span> : null}
      {entry.commit ? <code className="short-hash">{entry.commit.slice(0, 7)}</code> : null}
      <AbMarkers endpoint={endpoint} />
      {entry.commit ? (
        <RowButton
          label={t.worktrees.open(entry.shortName)}
          onClick={() => onWorktree({ commit: entry.commit ?? "", label: entry.shortName })}
        >
          ▣
        </RowButton>
      ) : null}
      {onSwitch ? (
        <RowButton label={t.switchBranch.action(entry.shortName)} onClick={onSwitch}>
          ⇄
        </RowButton>
      ) : null}
    </div>
  );
}

function RefChip({ label }: { label: RefLabelDto }) {
  const endpoint = refEndpoint(label);
  const handlers = useSelectHandlers(endpoint);
  return (
    <span
      className={`chip ref-chip ref-${label.kind}`}
      role="button"
      tabIndex={0}
      title={`${label.refName}\n${t.history.selectHelp}`}
      {...handlers}
    >
      {label.kind === "tag" ? "🏷 " : ""}
      {label.shortName}
      <AbMarkers endpoint={endpoint} />
    </span>
  );
}

/** Lines of a commit tooltip describing what it changed, once known. */
function changeLines(entry: CommitChangesEntry | undefined): string[] {
  if (!entry) return [];
  if (entry.status === "loading") return [t.history.changesPending];
  if (entry.status === "error") return [t.history.changesFailed(entry.error.message)];
  const changes = entry.changes;
  if (changes.unavailable) return [t.history.changesUnknown(changes.unavailable)];
  const listed = changes.components
    .slice(0, TOOLTIP_COMPONENTS)
    .map((c) => `${t.architecture.badge[c.status]} ${c.qualifiedName} (${linesText(c.lines)})`);
  const more = changes.total - listed.length;
  return [
    changes.total > 0 ? t.history.changeCount(changes.total) : t.history.noChanges,
    t.history.changesAgainst(changes.parent ? changes.parent.slice(0, 7) : null),
    ...listed,
    more > 0 ? t.history.moreComponents(more) : "",
  ];
}

function ChangeCount({ entry }: { entry: CommitChangesEntry | undefined }) {
  if (!entry || entry.status === "loading") return null;
  if (entry.status === "error" || entry.changes.unavailable) {
    return (
      <span className="change-count unknown" aria-label={t.history.changesUnknownShort}>
        ?
      </span>
    );
  }
  return (
    <span className="change-count" aria-label={t.history.changeCount(entry.changes.total)}>
      {formatNumber(entry.changes.total)}
    </span>
  );
}

function CommitRow({
  row,
  graphWidth,
  top,
  onWorktree,
  onDetails,
}: {
  row: HistoryRowDto;
  graphWidth: number;
  top: number;
  onWorktree: (request: WorktreeRequest) => void;
  onDetails: (commit: string) => void;
}) {
  const endpoint: Endpoint = { kind: "commit", id: row.id };
  const handlers = useSelectHandlers(endpoint);
  const sessionId = useMainStore((s) => s.session?.id);
  const entry = useCommitChanges((s) => s.entries.get(row.id));
  const request = useCommitChanges((s) => s.request);
  const hover = useCommitChanges((s) => s.hover);
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  // Hovering or focusing a row asks for its changes after a short pause, so
  // moving the pointer across the list computes nothing. It never selects.
  const enter = () => {
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => {
      if (sessionId) request(sessionId, row.id);
      hover(row.id);
    }, HOVER_DELAY_MS);
  };
  const leave = () => {
    window.clearTimeout(timer.current);
    if (useCommitChanges.getState().hovered === row.id) hover(null);
  };
  const author = row.author;
  const tooltip = [
    row.id,
    author ? t.history.author(author.name, formatGitTime(author.time, author.tzOffsetMinutes)) : "",
    row.isMerge ? t.history.mergeCommit : "",
    row.shallowBoundary ? t.history.shallowBoundary : "",
    ...changeLines(entry),
    t.history.selectHelp,
  ]
    .filter(Boolean)
    .join("\n");
  return (
    <div
      className={`commit-row ${row.isHead ? "is-head" : ""}`}
      style={{ top, height: ROW_HEIGHT }}
      role="button"
      tabIndex={0}
      title={tooltip}
      onMouseEnter={enter}
      onMouseLeave={leave}
      onFocus={enter}
      onBlur={leave}
      {...handlers}
    >
      <GraphCell row={row} width={graphWidth} />
      <span className="commit-subject">{row.subject || "(no message)"}</span>
      {row.refs.map((label) => (
        <RefChip key={label.refName} label={label} />
      ))}
      <AbMarkers endpoint={endpoint} />
      <ChangeCount entry={entry} />
      <code className="short-hash">{row.shortId}</code>
      {author ? <span className="muted small commit-date">{formatDate(author.time * 1000)}</span> : null}
      <RowButton label={t.history.details(row.shortId)} onClick={() => onDetails(row.id)}>
        ⓘ
      </RowButton>
      <RowButton label={t.worktrees.open(row.shortId)} onClick={() => onWorktree({ commit: row.id, label: row.shortId })}>
        ▣
      </RowButton>
      <button
        type="button"
        className="icon-button row-menu"
        aria-label={t.history.copyHashOf(row.shortId)}
        title={t.history.copyHash}
        onClick={(event) => {
          event.stopPropagation();
          void navigator.clipboard.writeText(row.id);
        }}
        onContextMenu={(event) => event.stopPropagation()}
      >
        ⧉
      </button>
    </div>
  );
}

function Section({ title, count, children }: { title: string; count: number; children: ReactNode }) {
  const [open, setOpen] = useState(true);
  return (
    <section className="history-section">
      <button type="button" className="section-toggle" aria-expanded={open} onClick={() => setOpen(!open)}>
        <span aria-hidden="true">{open ? "▾" : "▸"}</span> {title} <span className="muted">({count})</span>
      </button>
      {open ? <div>{children}</div> : null}
    </section>
  );
}

export function HistoryPanel() {
  const session = useMainStore((s) => s.session);
  const history = useMainStore((s) => s.history);
  const loadHistory = useMainStore((s) => s.loadHistory);
  const [filter, setFilter] = useState("");
  const [switchTo, setSwitchTo] = useState<string | null>(null);
  const [worktree, setWorktree] = useState<WorktreeRequest | null>(null);
  const [details, setDetails] = useState<string | null>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const commitsTop = useRef<HTMLDivElement>(null);
  const [scroll, setScroll] = useState({ top: 0, height: 600, offset: 0 });
  // Scroll position, viewport height and the commit list's offset, measured
  // outside render (on scroll and whenever the panel or its sections resize).
  const measure = useCallback(() => {
    const host = scroller.current;
    const list = commitsTop.current;
    if (!host || !list) return;
    const next = { top: host.scrollTop, height: host.clientHeight, offset: list.offsetTop };
    setScroll((s) => (s.top === next.top && s.height === next.height && s.offset === next.offset ? s : next));
  }, []);
  useEffect(() => {
    const host = scroller.current;
    if (!host || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(host);
    for (const child of host.children) observer.observe(child);
    return () => observer.disconnect();
  }, [measure, session]);

  const refs = useMemo(() => session?.refs.refs ?? [], [session]);
  const needle = filter.trim().toLowerCase();
  const visibleRefs = (kind: RefEntry["kind"]) =>
    refs.filter((r) => r.kind === kind && (!needle || r.shortName.toLowerCase().includes(needle)));

  const total = history.total ?? 0;
  const first = Math.max(0, Math.floor((scroll.top - scroll.offset) / ROW_HEIGHT) - OVERSCAN);
  const last = Math.min(total, Math.ceil((scroll.top - scroll.offset + scroll.height) / ROW_HEIGHT) + OVERSCAN);

  useEffect(() => {
    if (!session) return;
    for (let page = Math.floor(first / HISTORY_PAGE_SIZE) * HISTORY_PAGE_SIZE; page < last; page += HISTORY_PAGE_SIZE) {
      if (!history.rows.has(page)) void loadHistory(page);
    }
  }, [first, last, history.rows, loadHistory, session]);

  if (!session) return null;
  const head = session.refs.head;
  const rows: { index: number; row: HistoryRowDto }[] = [];
  let graphWidth = 1;
  for (let index = first; index < last; index++) {
    const row = history.rows.get(index);
    if (row) {
      rows.push({ index, row });
      graphWidth = Math.max(graphWidth, row.width);
    }
  }

  return (
    <div
      className="history-panel"
      ref={scroller}
      onScroll={measure}
    >
      <div className="history-points" role="group" aria-label={t.history.localPoints}>
        <PointRow endpoint={{ kind: "workingTree" }} label={t.endpoints.workingTree} />
        <PointRow endpoint={{ kind: "index" }} label={t.endpoints.stagingArea} />
        <PointRow
          endpoint={{ kind: "head" }}
          label={t.endpoints.head}
          detail={
            head.state === "detached"
              ? `detached ${head.commit.slice(0, 7)}`
              : head.commit
                ? head.refName.replace(/^refs\/heads\//, "")
                : t.endpoints.noCommits
          }
        />
      </div>
      <input
        className="filter-input"
        type="search"
        placeholder={t.history.filter}
        aria-label={t.history.filter}
        value={filter}
        onChange={(e) => setFilter(e.target.value)}
      />
      <Section title={t.history.localBranches} count={visibleRefs("localBranch").length}>
        {visibleRefs("localBranch").map((r) => (
          <RefRow
            key={r.refName}
            entry={r}
            onSwitch={head.state === "branch" && head.refName === r.refName ? undefined : () => setSwitchTo(r.refName)}
            onWorktree={setWorktree}
          />
        ))}
      </Section>
      <Section title={t.history.remoteBranches} count={visibleRefs("remoteBranch").length}>
        {visibleRefs("remoteBranch").map((r) => (
          <RefRow key={r.refName} entry={r} onWorktree={setWorktree} />
        ))}
      </Section>
      <Section title={t.history.tags} count={visibleRefs("tag").length}>
        {visibleRefs("tag").map((r) => (
          <RefRow key={r.refName} entry={r} onWorktree={setWorktree} />
        ))}
      </Section>
      <h3 className="commits-heading">
        {t.history.commits}{" "}
        <span className="muted small">{history.total !== null ? t.history.totalCommits(history.total) : t.common.loading}</span>
      </h3>
      {history.error ? (
        <p className="error-text" role="alert">
          {history.error.message}
        </p>
      ) : null}
      <div ref={commitsTop} className="commit-list" style={{ height: total * ROW_HEIGHT }} role="list" aria-label={t.history.commits}>
        {rows.map(({ index, row }) => (
          <CommitRow
            key={row.id}
            row={row}
            graphWidth={graphWidth}
            top={index * ROW_HEIGHT}
            onWorktree={setWorktree}
            onDetails={setDetails}
          />
        ))}
      </div>
      {switchTo ? (
        <SwitchDialog
          refName={switchTo}
          onClose={() => setSwitchTo(null)}
          onOpenWorktree={(commit, label) => {
            setSwitchTo(null);
            setWorktree({ commit, label });
          }}
        />
      ) : null}
      {details ? <CommitDetailsDialog commit={details} onClose={() => setDetails(null)} /> : null}
      {worktree ? (
        <OpenWorktreeDialog commit={worktree.commit} label={worktree.label} onClose={() => setWorktree(null)} />
      ) : null}
    </div>
  );
}
