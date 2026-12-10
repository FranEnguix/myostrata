/**
 * Architecture view state: the diagram of the current comparison for the
 * current perspective, analysis progress, filters, collapsed groups and the
 * pinned component. Requests are sequenced so that an older response never
 * replaces a newer one.
 */
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";

import { t } from "../../i18n/en-US";
import { events, ipc } from "../../services/ipc";
import type { AnalysisProgress } from "../../types/generated/AnalysisProgress";
import type { AppError } from "../../types/generated/AppError";
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import type { ArchitectureProgressEvent } from "../../types/generated/ArchitectureProgressEvent";
import type { ComparisonSide } from "../../types/generated/ComparisonSide";
import {
  DEFAULT_FILTERS,
  DEFAULT_VISIBLE_BUDGET,
  chain,
  groupsOf,
  initialCollapsed,
  perspectiveOf,
  withinBudget,
  type DiagramFilters,
  type DiagramView,
} from "./model";
import type { DependencyFocus } from "./neighborhood";
import { filtersRevealing } from "./search";
import type { Transform } from "./viewport";

export type ArchitectureLoad =
  | { status: "idle" }
  | { status: "loading"; comparisonId: number; progress: Partial<Record<ComparisonSide, AnalysisProgress>> }
  | { status: "ready"; comparisonId: number; diagram: ArchitectureDiagram }
  | { status: "error"; comparisonId: number; error: AppError };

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
  /** The comparison generation of `shown`. */
  shownComparisonId: number | null;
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
  /** Says that a newer diagram no longer has the pinned component, until dismissed. */
  pinNotice: string | null;
  /** Pan and zoom kept while the view is hidden, e.g. in Changed files. */
  viewport: Transform | null;
  /** Most boxes drawn at once; further groups collapse to meet it. */
  budget: number;
  /** Groups the budget collapsed in the last change, until dismissed. */
  budgetNotice: number | null;
  /** Keeps the current detail level while zooming out. */
  levelLock: boolean;
  /** Shows only a declaration's dependency neighborhood. */
  focus: DependencyFocus | null;
  /** The diagram, or its accessible outline. */
  presentation: "diagram" | "outline";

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
  dismissPinNotice: () => void;
  dismissBudgetNotice: () => void;
  /** Changes the budget; a lower one collapses more groups and says so. */
  setBudget: (budget: number) => void;
  setLevelLock: (locked: boolean) => void;
  saveViewport: (viewport: Transform) => void;
  /** Focuses a declaration's dependencies: pins it and expands the groups around it. */
  setFocus: (focus: DependencyFocus) => void;
  clearFocus: () => void;
  setPresentation: (presentation: "diagram" | "outline") => void;
}

let request = 0;

export const useArchitectureStore = create<ArchitectureState>((set, get) => {
  /** Sets the collapsed groups, collapsing more if the budget requires it, and says how many. */
  function collapse(collapsed: ReadonlySet<string>, keepOpen: ReadonlySet<string>) {
    const { shown, filters, budget } = get();
    if (!shown) {
      set({ collapsed });
      return;
    }
    const bounded = withinBudget(shown, filters, collapsed, budget, keepOpen);
    const added = bounded.size - collapsed.size;
    set({ collapsed: bounded, budgetNotice: added > 0 ? added : null });
  }

  return {
    sessionId: null,
    comparisonId: null,
    load: { status: "idle" },
    shown: null,
    shownComparisonId: null,
    filters: DEFAULT_FILTERS,
    collapsed: null,
    pinned: null,
    pinnedMember: null,
    revealRequest: null,
    revealNotice: null,
    pinNotice: null,
    viewport: null,
    budget: DEFAULT_VISIBLE_BUDGET,
    budgetNotice: null,
    levelLock: false,
    focus: null,
    presentation: "diagram",

    async request(sessionId, comparisonId) {
      const current = ++request;
      const sameSession = get().sessionId === sessionId;
      set({
        sessionId,
        comparisonId,
        load: { status: "loading", comparisonId, progress: {} },
        ...(sameSession ? {} : { shown: null, shownComparisonId: null, collapsed: null, pinned: null }),
      });
      try {
        const diagram = await ipc.getArchitecture(sessionId, comparisonId, perspectiveOf(get().filters.view));
        if (current !== request) return;
        const state = get();
        const groups = new Set(diagram.groups.map((g) => g.id));
        // A group filter survives only if its group still exists.
        const filters =
          state.filters.scopeGroup !== null && !groups.has(state.filters.scopeGroup)
            ? { ...state.filters, scopeGroup: null }
            : state.filters;
        const collapsed =
          state.collapsed === null
            ? initialCollapsed(diagram, filters, state.budget)
            : new Set([...state.collapsed].filter((id) => groups.has(id)));
        // A pin survives only if its component still exists, and its loss is said.
        const pinned = state.pinned && diagram.nodes.some((n) => n.id === state.pinned) ? state.pinned : null;
        const lost = state.pinned !== null && pinned === null;
        const pinNotice = lost
          ? t.architecture.pinGone(state.shown?.nodes.find((n) => n.id === state.pinned)?.name ?? null)
          : state.pinNotice;
        const focus = state.focus && diagram.nodes.some((n) => n.id === state.focus?.nodeId) ? state.focus : null;
        set({
          load: { status: "ready", comparisonId, diagram },
          shown: diagram,
          shownComparisonId: comparisonId,
          pinned,
          pinNotice,
          ...(lost ? { pinnedMember: null } : {}),
          focus,
          filters,
        });
        collapse(collapsed, openAround(diagram, pinned ? diagram.nodes.find((n) => n.id === pinned)?.group : null));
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
        shownComparisonId: null,
        collapsed: null,
        pinned: null,
        pinnedMember: null,
        revealRequest: null,
        revealNotice: null,
        pinNotice: null,
        viewport: null,
        budgetNotice: null,
        focus: null,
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
      const { collapsed, shown } = get();
      // Showing more can exceed the budget.
      if (collapsed && shown) collapse(collapsed, new Set());
    },

    toggleGroup(groupId) {
      const collapsed = new Set(get().collapsed ?? []);
      if (collapsed.has(groupId)) {
        collapsed.delete(groupId);
        const shown = get().shown;
        collapse(collapsed, shown ? openAround(shown, groupId) : new Set());
      } else {
        collapsed.add(groupId);
        set({ collapsed, budgetNotice: null });
      }
    },

    setCollapsed(groups) {
      collapse(new Set(groups), new Set());
    },

    pin(nodeId) {
      set({ pinned: nodeId, pinnedMember: null, ...(nodeId !== null ? { pinNotice: null } : {}) });
    },

    dismissPinNotice() {
      set({ pinNotice: null });
    },

    reveal(nodeId) {
      const { shown, revealRequest } = get();
      const node = shown?.nodes.find((n) => n.id === nodeId);
      if (!shown || !node) return;
      collapse(expandAround(shown, get().collapsed, node.group), openAround(shown, node.group));
      set({
        pinned: nodeId,
        pinnedMember: null,
        revealRequest: { kind: "node", id: nodeId, sequence: (revealRequest?.sequence ?? 0) + 1 },
      });
    },

    revealResult(nodeId, memberId = null) {
      const node = get().shown?.nodes.find((n) => n.id === nodeId);
      if (!node) return;
      const shown = get().shown;
      const change = shown ? filtersRevealing(node, get().filters, groupsOf(shown)) : null;
      set({ revealNotice: change && change.changes.length > 0 ? change.changes : null });
      if (change) get().setFilters(change.filters);
      get().reveal(nodeId);
      set({ pinnedMember: memberId });
    },

    revealGroup(groupId) {
      const { shown, revealRequest, filters } = get();
      if (!shown?.groups.some((g) => g.id === groupId)) return;
      // A group outside the group filter would show nothing: clear the filter, and say so.
      if (filters.scopeGroup !== null) {
        const groups = groupsOf(shown);
        const scope = filters.scopeGroup;
        if (!chain(groups, groupId).includes(scope) && !chain(groups, scope).includes(groupId)) {
          set({ revealNotice: [t.architecture.search.clearedGroup(groups.get(scope)?.label ?? scope)] });
          get().setFilters({ scopeGroup: null });
        }
      }
      collapse(expandAround(shown, get().collapsed, groupId), openAround(shown, groupId));
      set({ revealRequest: { kind: "group", id: groupId, sequence: (revealRequest?.sequence ?? 0) + 1 } });
    },

    dismissRevealNotice() {
      set({ revealNotice: null });
    },

    dismissBudgetNotice() {
      set({ budgetNotice: null });
    },

    setBudget(budget) {
      if (!Number.isFinite(budget) || budget < 1 || budget === get().budget) return;
      set({ budget });
      const { collapsed } = get();
      if (collapsed !== null) collapse(collapsed, new Set());
    },

    setLevelLock(locked) {
      set({ levelLock: locked });
    },

    setFocus(focus) {
      set({ focus });
      get().reveal(focus.nodeId);
    },

    clearFocus() {
      set({ focus: null });
    },

    setPresentation(presentation) {
      set({ presentation });
    },
  };
});

/** A group and its ancestors, which the budget must leave open. */
function openAround(diagram: ArchitectureDiagram, group: string | null | undefined): Set<string> {
  return new Set(chain(new Map(diagram.groups.map((g) => [g.id, g])), group));
}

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
