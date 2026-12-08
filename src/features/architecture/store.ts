/**
 * Architecture view state: the diagram of the current comparison for the
 * current perspective, analysis progress, filters, collapsed groups and the
 * pinned component. Requests are sequenced so that an older response never
 * replaces a newer one.
 */
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";

import { events, ipc } from "../../services/ipc";
import type { AnalysisProgress } from "../../types/generated/AnalysisProgress";
import type { AppError } from "../../types/generated/AppError";
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import type { ArchitectureProgressEvent } from "../../types/generated/ArchitectureProgressEvent";
import type { ComparisonSide } from "../../types/generated/ComparisonSide";
import { DEFAULT_FILTERS, initialCollapsed, perspectiveOf, type DiagramFilters, type DiagramView } from "./model";
import { filtersRevealing } from "./search";
import type { Transform } from "./viewport";

export type ArchitectureLoad =
  | { status: "idle" }
  | { status: "loading"; comparisonId: number; progress: Partial<Record<ComparisonSide, AnalysisProgress>> }
  | { status: "ready"; comparisonId: number; diagram: ArchitectureDiagram }
  | { status: "error"; comparisonId: number; error: AppError };

export type HeatMetric = "lines" | "members" | "relations";

export interface RevealRequest {
  kind: "node" | "group";
  id: string;
  sequence: number;
}

interface ArchitectureState {
  sessionId: string | null;
  comparisonId: number | null;
  load: ArchitectureLoad;
  /** The last diagram shown, kept (and labeled stale) while a newer one loads. */
  shown: ArchitectureDiagram | null;
  filters: DiagramFilters;
  /** Collapsed groups; `null` until a diagram chooses the initial set. */
  collapsed: ReadonlySet<string> | null;
  pinned: string | null;
  /** A member of the pinned declaration to mark, e.g. a search result. */
  pinnedMember: string | null;
  /** The last declaration or group to bring into view, e.g. from search or a link in the details. */
  revealRequest: RevealRequest | null;
  /** Filter changes made to reveal a search result, until dismissed. */
  revealNotice: string[] | null;
  /** Pan and zoom kept while the view is hidden, e.g. in Changed files. */
  viewport: Transform | null;
  heat: boolean;
  heatMetric: HeatMetric;

  request: (sessionId: string, comparisonId: number) => Promise<void>;
  reset: () => void;
  setView: (view: DiagramView) => void;
  setFilters: (patch: Partial<DiagramFilters>) => void;
  toggleGroup: (groupId: string) => void;
  setCollapsed: (groups: ReadonlySet<string>) => void;
  pin: (nodeId: string | null) => void;
  /** Pins a declaration and brings it into view, expanding its collapsed groups. */
  reveal: (nodeId: string) => void;
  /** Like `reveal`, also changing the filters that hide the declaration, and saying so. */
  revealResult: (nodeId: string, memberId?: string | null) => void;
  /** Expands a group and its ancestors and fits the view to it. */
  revealGroup: (groupId: string) => void;
  dismissRevealNotice: () => void;
  saveViewport: (viewport: Transform) => void;
  setHeat: (on: boolean, metric?: HeatMetric) => void;
}

let request = 0;

export const useArchitectureStore = create<ArchitectureState>((set, get) => ({
  sessionId: null,
  comparisonId: null,
  load: { status: "idle" },
  shown: null,
  filters: DEFAULT_FILTERS,
  collapsed: null,
  pinned: null,
  pinnedMember: null,
  revealRequest: null,
  revealNotice: null,
  viewport: null,
  heat: false,
  heatMetric: "lines",

  async request(sessionId, comparisonId) {
    const current = ++request;
    const sameSession = get().sessionId === sessionId;
    set({
      sessionId,
      comparisonId,
      load: { status: "loading", comparisonId, progress: {} },
      ...(sameSession ? {} : { shown: null, collapsed: null, pinned: null }),
    });
    try {
      const diagram = await ipc.getArchitecture(sessionId, comparisonId, perspectiveOf(get().filters.view));
      if (current !== request) return;
      const state = get();
      const groups = new Set(diagram.groups.map((g) => g.id));
      const collapsed =
        state.collapsed === null
          ? initialCollapsed(diagram, state.filters)
          : new Set([...state.collapsed].filter((id) => groups.has(id)));
      // A pin survives only if its component still exists.
      const pinned = state.pinned && diagram.nodes.some((n) => n.id === state.pinned) ? state.pinned : null;
      set({ load: { status: "ready", comparisonId, diagram }, shown: diagram, collapsed, pinned });
    } catch (error) {
      if (current !== request) return;
      const appError = error as AppError;
      // A newer comparison is on its way; it will be requested separately.
      if (appError.code === "STALE_GENERATION") return;
      set({ load: { status: "error", comparisonId, error: appError } });
    }
  },

  reset() {
    request += 1;
    set({
      sessionId: null,
      comparisonId: null,
      load: { status: "idle" },
      shown: null,
      collapsed: null,
      pinned: null,
      pinnedMember: null,
      revealRequest: null,
      revealNotice: null,
      viewport: null,
    });
  },

  saveViewport(viewport) {
    set({ viewport });
  },

  setView(view) {
    const previous = get().filters;
    set({ filters: { ...previous, view } });
    const { sessionId, comparisonId } = get();
    if (perspectiveOf(previous.view) !== perspectiveOf(view) && sessionId && comparisonId !== null) {
      void get().request(sessionId, comparisonId);
    }
  },

  setFilters(patch) {
    set({ filters: { ...get().filters, ...patch } });
  },

  toggleGroup(groupId) {
    const collapsed = new Set(get().collapsed ?? []);
    if (collapsed.has(groupId)) collapsed.delete(groupId);
    else collapsed.add(groupId);
    set({ collapsed });
  },

  setCollapsed(groups) {
    set({ collapsed: new Set(groups) });
  },

  pin(nodeId) {
    set({ pinned: nodeId, pinnedMember: null });
  },

  reveal(nodeId) {
    const { shown, revealRequest } = get();
    const node = shown?.nodes.find((n) => n.id === nodeId);
    if (!shown || !node) return;
    set({
      pinned: nodeId,
      pinnedMember: null,
      collapsed: expandAround(shown, get().collapsed, node.group),
      revealRequest: { kind: "node", id: nodeId, sequence: (revealRequest?.sequence ?? 0) + 1 },
    });
  },

  revealResult(nodeId, memberId = null) {
    const node = get().shown?.nodes.find((n) => n.id === nodeId);
    if (!node) return;
    const change = filtersRevealing(node, get().filters);
    set({ revealNotice: change && change.changes.length > 0 ? change.changes : null });
    if (change) get().setFilters(change.filters);
    get().reveal(nodeId);
    set({ pinnedMember: memberId });
  },

  revealGroup(groupId) {
    const { shown, revealRequest } = get();
    if (!shown?.groups.some((g) => g.id === groupId)) return;
    set({
      collapsed: expandAround(shown, get().collapsed, groupId),
      revealRequest: { kind: "group", id: groupId, sequence: (revealRequest?.sequence ?? 0) + 1 },
    });
  },

  dismissRevealNotice() {
    set({ revealNotice: null });
  },

  setHeat(on, metric) {
    set({ heat: on, ...(metric ? { heatMetric: metric } : {}) });
  },
}));

/** The collapsed groups without `group` and its ancestors. */
function expandAround(
  diagram: ArchitectureDiagram,
  collapsed: ReadonlySet<string> | null,
  group: string | null,
): Set<string> {
  const parents = new Map(diagram.groups.map((g) => [g.id, g.parent ?? null]));
  const open = new Set(collapsed ?? []);
  const seen = new Set<string>();
  for (let current = group; current !== null && !seen.has(current); current = parents.get(current) ?? null) {
    seen.add(current);
    open.delete(current);
  }
  return open;
}

/** Forwards analysis progress for the comparison being loaded. */
export async function listenForArchitectureProgress(): Promise<() => void> {
  return listen<ArchitectureProgressEvent>(events.architectureProgress, (event) => {
    const { load } = useArchitectureStore.getState();
    const { comparisonId, side, phase, done, total } = event.payload;
    if (load.status !== "loading" || load.comparisonId !== comparisonId) return;
    useArchitectureStore.setState({
      load: { ...load, progress: { ...load.progress, [side]: { phase, done, total } } },
    });
  });
}
