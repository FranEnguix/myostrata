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
import type { Transform } from "./viewport";

export type ArchitectureLoad =
  | { status: "idle" }
  | { status: "loading"; comparisonId: number; progress: Partial<Record<ComparisonSide, AnalysisProgress>> }
  | { status: "ready"; comparisonId: number; diagram: ArchitectureDiagram }
  | { status: "error"; comparisonId: number; error: AppError };

export type HeatMetric = "lines" | "members" | "relations";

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
  /** The last declaration to bring into view, e.g. from a link in the details. */
  revealRequest: { id: string; sequence: number } | null;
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
  revealRequest: null,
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
      revealRequest: null,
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
    set({ pinned: nodeId });
  },

  reveal(nodeId) {
    const { shown, collapsed, revealRequest } = get();
    const node = shown?.nodes.find((n) => n.id === nodeId);
    if (!shown || !node) return;
    const parents = new Map(shown.groups.map((g) => [g.id, g.parent ?? null]));
    const open = new Set(collapsed ?? []);
    for (let group: string | null = node.group; group !== null && open.size > 0; group = parents.get(group) ?? null) {
      open.delete(group);
    }
    set({
      pinned: nodeId,
      collapsed: open,
      revealRequest: { id: nodeId, sequence: (revealRequest?.sequence ?? 0) + 1 },
    });
  },

  setHeat(on, metric) {
    set({ heat: on, ...(metric ? { heatMetric: metric } : {}) });
  },
}));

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
