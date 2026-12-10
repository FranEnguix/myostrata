/**
 * The central Architecture view: the combined UML diagram of the current
 * comparison with pan, zoom, fit, hover highlighting, pinning, view and
 * filter controls, and its loading, empty and error states.
 */
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";

import { currentResult, useMainStore } from "../../app/store";
import { t } from "../../i18n/en-US";
import { formatNumber } from "../../i18n/format";
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import type { ChangeStatus } from "../../types/generated/ChangeStatus";
import type { HeatMetric } from "../../types/generated/HeatMetric";
import type { RelationshipKind } from "../../types/generated/RelationshipKind";
import type { SourceLanguage } from "../../types/generated/SourceLanguage";
import { ExportDialog, type ExportSource } from "../export/ExportDialog";
import { hoveredChanges, matchDiagram, useCommitChanges } from "../git-history/commitChanges";
import { DiagramLayers, DiagramMarkers } from "./DiagramLayers";
import { applyArrangement, movable, savedPosition, type Arrangement } from "./arrange";
import { useArrangementStore } from "./arrangementStore";
import { compareNode, explainExternal } from "./compare";
import { OutlineView } from "./OutlineView";
import { GoToGroup, SearchBox } from "./SearchBox";
import { groupTree } from "./search";
import {
  describe,
  highlightOf,
  nodesHighlight,
  pinnedTarget,
  sameTarget,
  targetOf,
  type DiagramTarget,
  type TooltipContent,
} from "./interaction";
import { LayoutSuperseded, layoutDiagram, type DiagramLayout, type PlacedNode, type Point } from "./layout";
import { createMeasure } from "./measure";
import { heatOf, type Heat } from "./heat";
import { chain, overviewGroups, visibleGraph, type DiagramView, type VisibleGraph } from "./model";
import { neighborhood } from "./neighborhood";
import { AGGREGATE_THRESHOLD, OVERVIEW_MAX_ZOOM, anchorAt, locate, zoomedOut, type Anchor } from "./semantic";
import { useArchitectureStore, type ArchitectureLoad, type RevealRequest } from "./store";
import {
  IDENTITY,
  PAN_THRESHOLD,
  ZOOM_STEP,
  contains,
  expand,
  fitTransform,
  showsRows,
  visibleWorld,
  zoomAt,
  type Transform,
} from "./viewport";
import type { Rect } from "./layout";

const NO_GROUPS: ReadonlySet<string> = new Set();
const VIEWS: DiagramView[] = ["combined", "base", "target", "changed"];
const STATUSES: ChangeStatus[] = ["added", "deleted", "modified", "relocated", "unchanged", "unknown"];
const RELATIONS: RelationshipKind[] = ["generalization", "realization", "association", "dependency", "composition", "aggregation"];
const PAN_KEY_STEP = 48;
/** How far the arrow keys move a component in move mode (with Shift: five times as far). */
const MOVE_KEY_STEP = 8;
const HEAT_METRICS: HeatMetric[] = ["changedLines", "changedMembers", "changedRelations"];

function afterFrame(callback: () => void) {
  if (typeof requestAnimationFrame === "function") requestAnimationFrame(() => callback());
  else setTimeout(callback, 16);
}

let sharedMeasure: ReturnType<typeof createMeasure> | null = null;
function measureText() {
  sharedMeasure ??= createMeasure();
  return sharedMeasure;
}

interface Arranged {
  graph: VisibleGraph;
  /** The last valid automatic layout, kept while a newer one is computed. */
  layout: DiagramLayout | null;
  /** The graph `layout` is for. */
  layoutGraph: VisibleGraph | null;
  error: string | null;
}

interface ViewState {
  t: Transform;
  rows: boolean;
  /** Zoomed out far enough for the aggregated overview. */
  aggregated: boolean;
  cull: Rect | null;
  cullK: number;
}

export function ArchitectureView() {
  const session = useMainStore((s) => s.session);
  const comparison = useMainStore((s) => s.comparison);
  const result = currentResult(comparison);
  const sessionId = session?.id ?? null;
  const comparisonId = result?.comparisonId ?? null;

  const load = useArchitectureStore((s) => s.load);
  const diagram = useArchitectureStore((s) => s.shown);
  const filters = useArchitectureStore((s) => s.filters);
  const collapsed = useArchitectureStore((s) => s.collapsed);
  const pinned = useArchitectureStore((s) => s.pinned);
  const requestedSession = useArchitectureStore((s) => s.sessionId);
  const requestedComparison = useArchitectureStore((s) => s.comparisonId);
  const request = useArchitectureStore((s) => s.request);
  const pin = useArchitectureStore((s) => s.pin);
  const toggleGroup = useArchitectureStore((s) => s.toggleGroup);
  const levelLock = useArchitectureStore((s) => s.levelLock);
  const focus = useArchitectureStore((s) => s.focus);
  const clearFocus = useArchitectureStore((s) => s.clearFocus);
  const settings = useMainStore((s) => s.settings);
  const heatOn = settings?.heatMapEnabled ?? false;
  const heatMetric = settings?.heatMetric ?? "changedLines";
  const reduceDimming = settings?.reduceDimming ?? false;
  const presentation = useArchitectureStore((s) => s.presentation);
  const outlined = presentation === "outline" && diagram !== null;

  // External placeholders follow the remembered setting.
  const showExternals = settings?.showExternalPlaceholders;
  useEffect(() => {
    if (showExternals === undefined) return;
    const { filters: current, setFilters } = useArchitectureStore.getState();
    if (current.showExternals !== showExternals) setFilters({ showExternals });
  }, [showExternals]);

  // The visible budget follows the remembered setting.
  const visibleBudget = settings?.visibleBudget;
  useEffect(() => {
    if (visibleBudget !== undefined) useArchitectureStore.getState().setBudget(visibleBudget);
  }, [visibleBudget]);

  // Ask for the diagram of the comparison on display.
  useEffect(() => {
    if (sessionId === null || comparisonId === null) return;
    if (requestedSession === sessionId && requestedComparison === comparisonId) return;
    void request(sessionId, comparisonId);
  }, [sessionId, comparisonId, requestedSession, requestedComparison, request]);

  const measure = measureText();
  const containerRef = useRef<HTMLDivElement>(null);
  const sizeRef = useRef({ width: 0, height: 0 });
  // Resume where the view was left, e.g. after visiting Changed files.
  const [view, setViewState] = useState<ViewState>(() => {
    const saved = useArchitectureStore.getState().viewport;
    const k = saved?.k ?? 1;
    return { t: saved ?? IDENTITY, rows: showsRows(k, true), aggregated: zoomedOut(k, false), cull: null, cullK: k };
  });

  // Zoomed out, the first splitting level of groups is drawn as aggregates,
  // except around the pinned declaration and unless the level is locked.
  const overview = useMemo(() => (diagram ? overviewGroups(diagram, filters) : NO_GROUPS), [diagram, filters]);
  const pinnedGroups = useMemo(() => {
    const node = pinned ? diagram?.nodes.find((n) => n.id === pinned) : undefined;
    return new Set(diagram && node ? chain(new Map(diagram.groups.map((g) => [g.id, g])), node.group) : []);
  }, [diagram, pinned]);
  const effectiveCollapsed = useMemo(() => {
    const base = collapsed ?? NO_GROUPS;
    if (!view.aggregated || levelLock || overview.size < 2) return base;
    const extra = [...overview].filter((id) => !base.has(id) && !pinnedGroups.has(id));
    return extra.length === 0 ? base : new Set([...base, ...extra]);
  }, [collapsed, view.aggregated, levelLock, overview, pinnedGroups]);
  const overviewShown = effectiveCollapsed !== (collapsed ?? NO_GROUPS);
  const hood = useMemo(
    () => (diagram && focus ? neighborhood(diagram, filters, focus) : null),
    [diagram, filters, focus],
  );
  const graph = useMemo(
    () => (diagram ? visibleGraph(diagram, filters, effectiveCollapsed, hood?.nodes) : null),
    [diagram, filters, effectiveCollapsed, hood],
  );
  const viewRef = useRef(view);
  const fitPending = useRef(useArchitectureStore.getState().viewport === null);
  /** The last layout drawn and the graph it is for, for handlers outside React's render. */
  const layoutRef = useRef<DiagramLayout | null>(null);
  const arrangedFor = useRef<VisibleGraph | null>(null);
  const graphRef = useRef<VisibleGraph | null>(null);
  /** A declaration or group to show once the layout reflecting the reveal is drawn. */
  const pendingReveal = useRef<RevealRequest | null>(null);
  /** What was at the center when the detail level switched, to keep it there after the new layout. */
  const pendingAnchor = useRef<{ anchor: Anchor | null; fit: boolean } | null>(null);
  /** Set while a fit is applied, so a level switch it causes fits the new layout too. */
  const fitting = useRef(false);
  const levelLockRef = useRef(levelLock);
  useEffect(() => {
    levelLockRef.current = levelLock;
  }, [levelLock]);

  const apply = useCallback((next: Transform) => {
    const previous = viewRef.current;
    const { width, height } = sizeRef.current;
    let { cull, cullK } = previous;
    if (width > 0 && height > 0) {
      const world = visibleWorld(next, width, height);
      // Re-cull only when the view leaves the drawn margin or the zoom changes a lot.
      if (!cull || !contains(cull, world) || next.k > cullK * 1.5 || next.k < cullK / 1.5) {
        cull = expand(world, 0.5);
        cullK = next.k;
      }
    } else {
      cull = null;
    }
    const aggregated = zoomedOut(next.k, previous.aggregated);
    if (aggregated !== previous.aggregated && layoutRef.current && width > 0 && height > 0) {
      const center = { x: (width / 2 - next.x) / next.k, y: (height / 2 - next.y) / next.k };
      const switched = { anchor: anchorAt(layoutRef.current, center), fit: fitting.current };
      pendingAnchor.current = switched;
      // Without a new layout (nothing to aggregate, or a locked level) there is nothing to keep.
      afterFrame(() => {
        if (pendingAnchor.current === switched && arrangedFor.current === graphRef.current) pendingAnchor.current = null;
      });
    }
    const state = { t: next, rows: showsRows(next.k, previous.rows), aggregated, cull, cullK };
    viewRef.current = state;
    setViewState(state);
  }, []);

  /** Fits a layout, staying in the overview when it is the one drawn. */
  const fitLayout = useCallback(
    (placed: DiagramLayout, overviewDrawn: boolean) => {
      const { width, height } = sizeRef.current;
      if (width === 0 || height === 0) return;
      fitting.current = true;
      apply(
        fitTransform({ x: 0, y: 0, width: placed.width, height: placed.height }, width, height, overviewDrawn ? OVERVIEW_MAX_ZOOM : 1),
      );
      fitting.current = false;
    },
    [apply],
  );

  /**
   * Fits the view to a revealed group, or centers a revealed declaration's
   * box (or the box holding its row) when it is out of view.
   */
  const showRevealed = useCallback(
    (placedLayout: DiagramLayout, reveal: RevealRequest) => {
      const { width, height } = sizeRef.current;
      if (width === 0 || height === 0) return;
      if (reveal.kind === "group") {
        const frame = placedLayout.groups.find((g) => g.group.id === reveal.id);
        if (!frame) return;
        const fit = fitTransform(expand(frame, 0.04), width, height);
        // A group too large to fit above the overview is centered just above it, so it stays open.
        const floor = levelLockRef.current ? 0 : AGGREGATE_THRESHOLD * 1.1;
        if (fit.k >= floor) {
          apply(fit);
        } else {
          apply({
            k: floor,
            x: width / 2 - (frame.x + frame.width / 2) * floor,
            y: height / 2 - (frame.y + frame.height / 2) * floor,
          });
        }
        return;
      }
      const target = pinnedTarget(placedLayout, reveal.id);
      const visual = target?.type === "node" ? target.id : target?.type === "row" ? target.node : null;
      const placed = visual ? placedLayout.nodes.find((n) => n.visual.id === visual) : undefined;
      if (!placed) return;
      const current = viewRef.current.t;
      if (contains(visibleWorld(current, width, height), placed)) return;
      apply({
        k: current.k,
        x: width / 2 - (placed.x + placed.width / 2) * current.k,
        y: height / 2 - (placed.y + placed.height / 2) * current.k,
      });
    },
    [apply],
  );

  const [arranged, setArranged] = useState<Arranged | null>(null);
  const arranging = graph !== null && graph.nodes.length > 0 && arranged?.graph !== graph;

  // The user's positions, applied to the automatic layout.
  const positions = useArrangementStore((s) => s.positions);
  const moving = useArrangementStore((s) => s.moving);
  const openArrangement = useArrangementStore((s) => s.open);
  useEffect(() => {
    void openArrangement(sessionId);
  }, [sessionId, openArrangement]);
  const auto = arranged?.layout ?? null;
  const autoGraph = arranged?.layoutGraph ?? null;
  const arrangement = useMemo(
    () => (auto && autoGraph ? applyArrangement(auto, positions, autoGraph) : null),
    [auto, autoGraph, positions],
  );
  const layout = arrangement?.layout ?? null;
  useEffect(() => {
    if (layout) layoutRef.current = layout;
  }, [layout]);

  useEffect(() => {
    graphRef.current = graph;
  }, [graph]);

  const previousSession = useRef(sessionId);
  useEffect(() => {
    if (previousSession.current !== sessionId) fitPending.current = true;
    previousSession.current = sessionId;
  }, [sessionId]);

  useEffect(() => {
    return () => useArchitectureStore.getState().saveViewport(viewRef.current.t);
  }, []);

  /** Fits the diagram the first time both it and the canvas size are known. */
  const fitIfPending = useCallback(() => {
    const placed = layoutRef.current;
    const { width, height } = sizeRef.current;
    if (!fitPending.current || !placed || width === 0 || height === 0) return;
    fitPending.current = false;
    fitLayout(placed, false);
  }, [fitLayout]);

  useEffect(() => {
    if (!graph || graph.nodes.length === 0) return;
    let live = true;
    layoutDiagram(graph, measure).then(
      (automatic) => {
        if (!live) return;
        setArranged({ graph, layout: automatic, layoutGraph: graph, error: null });
        const next = applyArrangement(automatic, useArrangementStore.getState().positions, graph).layout;
        layoutRef.current = next;
        arrangedFor.current = graph;
        fitIfPending();
        const switched = pendingAnchor.current;
        pendingAnchor.current = null;
        if (switched?.fit) {
          fitLayout(next, viewRef.current.aggregated && !levelLockRef.current);
        } else if (switched?.anchor && diagram) {
          const rect = locate(next, switched.anchor, diagram);
          const { width, height } = sizeRef.current;
          const current = viewRef.current.t;
          if (rect && width > 0) {
            apply({
              k: current.k,
              x: width / 2 - (rect.x + rect.width / 2) * current.k,
              y: height / 2 - (rect.y + rect.height / 2) * current.k,
            });
          }
        }
        const reveal = pendingReveal.current;
        pendingReveal.current = null;
        if (reveal) showRevealed(next, reveal);
      },
      (error: unknown) => {
        if (!live || error instanceof LayoutSuperseded) return;
        const message = error instanceof Error ? error.message : String(error);
        setArranged((previous) => ({
          graph,
          layout: previous?.layout ?? null,
          layoutGraph: previous?.layoutGraph ?? null,
          error: message,
        }));
      },
    );
    return () => {
      live = false;
    };
  }, [graph, diagram, measure, apply, showRevealed, fitIfPending, fitLayout]);

  // Keep the diagram's center when the panels or the window resize.
  useEffect(() => {
    const element = containerRef.current;
    if (!element || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      const box = entries[0]?.contentRect;
      if (!box) return;
      const previous = sizeRef.current;
      sizeRef.current = { width: box.width, height: box.height };
      const current = viewRef.current.t;
      if (previous.width > 0 && previous.height > 0) {
        apply({
          ...current,
          x: current.x + (box.width - previous.width) / 2,
          y: current.y + (box.height - previous.height) / 2,
        });
      } else {
        apply(current);
        fitIfPending();
      }
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, [apply, fitIfPending]);

  // Wheel zoom at the pointer; the listener must not be passive to keep the page still.
  useEffect(() => {
    const element = containerRef.current;
    if (!element) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      const bounds = element.getBoundingClientRect();
      const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? bounds.height : 1;
      const factor = Math.min(2, Math.max(0.5, Math.exp(-event.deltaY * unit * 0.0015)));
      apply(zoomAt(viewRef.current.t, factor, event.clientX - bounds.left, event.clientY - bounds.top));
    };
    element.addEventListener("wheel", onWheel, { passive: false });
    return () => element.removeEventListener("wheel", onWheel);
  }, [apply]);

  const zoomBy = useCallback(
    (factor: number) => {
      const { width, height } = sizeRef.current;
      apply(zoomAt(viewRef.current.t, factor, width / 2, height / 2));
    },
    [apply],
  );

  const fitAll = useCallback(() => {
    if (layout) fitLayout(layout, overviewShown);
  }, [fitLayout, layout, overviewShown]);

  // Show a revealed declaration or group: after the next frame, either the
  // drawn layout already reflects the reveal, or a new layout will show it.
  useEffect(() => {
    return useArchitectureStore.subscribe((state, previous) => {
      const reveal = state.revealRequest;
      if (!reveal || reveal === previous.revealRequest) return;
      pendingReveal.current = reveal;
      afterFrame(() => {
        const placed = layoutRef.current;
        if (pendingReveal.current !== reveal || !placed || arrangedFor.current !== graphRef.current) return;
        pendingReveal.current = null;
        showRevealed(placed, reveal);
      });
    });
  }, [showRevealed]);

  // Pointer: a press becomes a pan only past the threshold, so clicks still
  // pin. In move mode, pressing a component's box moves the component.
  const drag = useRef<{
    pointer: number;
    x: number;
    y: number;
    from: Transform;
    panning: boolean;
    node: PlacedNode | null;
  } | null>(null);
  const dragged = useRef(false);
  const [panning, setPanning] = useState(false);
  const [ghost, setGhost] = useState<{ node: PlacedNode; dx: number; dy: number } | null>(null);
  const [hover, setHover] = useState<DiagramTarget | null>(null);
  const [pointer, setPointer] = useState<{ x: number; y: number } | null>(null);
  const [announcement, setAnnouncement] = useState("");
  const place = useArrangementStore((s) => s.place);

  /** Saves where a component goes, as the arrangement resolves it. */
  const moveTo = (node: PlacedNode, at: Point) => {
    if (!auto || !autoGraph || !layout || node.visual.type !== "symbol") return;
    const id = node.visual.id;
    const result = applyArrangement(auto, { ...positions, [id]: savedPosition(layout, node.visual, at) }, autoGraph);
    const resolved = result.placed.get(id);
    if (resolved) {
      place(id, resolved);
      setAnnouncement(t.architecture.arrange.moved(node.visual.node.name));
    } else {
      setAnnouncement(t.architecture.arrange.notPlaced(node.visual.node.name));
    }
  };

  /** Moves the pinned component with the keyboard; false when there is none to move. */
  const nudge = (dx: number, dy: number): boolean => {
    if (!moving || !layout || pinned === null) return false;
    const placed = layout.nodes.find((n) => n.visual.id === pinned);
    if (!placed || !movable(placed.visual)) return false;
    moveTo(placed, { x: placed.x + dx, y: placed.y + dy });
    return true;
  };

  const onPointerDown = (event: React.PointerEvent<SVGSVGElement>) => {
    if (event.button !== 0 && event.button !== 1) return;
    let node: PlacedNode | null = null;
    if (moving && event.button === 0 && layout) {
      const target = targetOf(event.target);
      const id = target?.type === "node" ? target.id : target?.type === "row" ? target.node : null;
      const placed = id === null ? undefined : layout.nodes.find((n) => n.visual.id === id);
      if (placed && movable(placed.visual)) node = placed;
    }
    drag.current = {
      pointer: event.pointerId,
      x: event.clientX,
      y: event.clientY,
      from: viewRef.current.t,
      panning: false,
      node,
    };
    dragged.current = false;
  };

  const onPointerMove = (event: React.PointerEvent<SVGSVGElement>) => {
    const current = drag.current;
    if (current && current.pointer === event.pointerId) {
      const dx = event.clientX - current.x;
      const dy = event.clientY - current.y;
      if (!current.panning && Math.hypot(dx, dy) >= PAN_THRESHOLD) {
        current.panning = true;
        dragged.current = true;
        event.currentTarget.setPointerCapture(event.pointerId);
        setPanning(true);
        setHover(null);
        setPointer(null);
      }
      if (current.panning) {
        if (current.node) setGhost({ node: current.node, dx: dx / current.from.k, dy: dy / current.from.k });
        else apply({ k: current.from.k, x: current.from.x + dx, y: current.from.y + dy });
        return;
      }
    }
    const bounds = containerRef.current?.getBoundingClientRect();
    if (bounds && hover) setPointer({ x: event.clientX - bounds.left, y: event.clientY - bounds.top });
  };

  const endDrag = (event: React.PointerEvent<SVGSVGElement>) => {
    const current = drag.current;
    if (current?.pointer !== event.pointerId) return;
    if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId);
    drag.current = null;
    setPanning(false);
    setGhost(null);
    if (current.node && current.panning && event.type === "pointerup") {
      const k = current.from.k;
      moveTo(current.node, {
        x: current.node.x + (event.clientX - current.x) / k,
        y: current.node.y + (event.clientY - current.y) / k,
      });
    }
  };

  const onPointerOver = (event: React.PointerEvent<SVGSVGElement>) => {
    if (panning) return;
    const target = targetOf(event.target);
    const effective = target?.type === "toggle" ? null : target;
    if (!sameTarget(effective, hover)) setHover(effective);
    const bounds = containerRef.current?.getBoundingClientRect();
    if (bounds) setPointer({ x: event.clientX - bounds.left, y: event.clientY - bounds.top });
  };

  const activate = (target: DiagramTarget | null) => {
    if (!target) {
      pin(null);
      return;
    }
    switch (target.type) {
      case "toggle":
        toggleGroup(target.id);
        return;
      case "node": {
        const placed = layout?.nodes.find((n) => n.visual.id === target.id);
        if (placed?.visual.type === "aggregate") {
          if (collapsed?.has(placed.visual.group.id)) {
            toggleGroup(placed.visual.group.id);
          } else {
            // An overview aggregate opens by zooming in on it, past the overview.
            const { width, height } = sizeRef.current;
            const k = AGGREGATE_THRESHOLD * 1.15;
            apply({
              k,
              x: width / 2 - (placed.x + placed.width / 2) * k,
              y: height / 2 - (placed.y + placed.height / 2) * k,
            });
          }
        } else if (placed?.visual.type === "symbol") {
          pin(target.id);
        }
        return;
      }
      case "row": {
        const placed = layout?.nodes.find((n) => n.visual.id === target.node);
        const row = placed?.visual.type === "symbol" ? placed.visual.rows.find((r) => r.id === target.row) : undefined;
        pin(row?.nodeId ?? target.node);
        return;
      }
      case "group": {
        const placed = layout?.groups.find((g) => g.group.id === target.id);
        if (placed?.group.moduleNode && diagram?.nodes.some((n) => n.id === placed.group.moduleNode)) {
          pin(placed.group.moduleNode);
        } else {
          pin(null);
        }
        return;
      }
      case "edge":
        return;
    }
  };

  /** Opens the source comparison of a target; false when it has none. */
  const compareAt = (target: DiagramTarget | null): boolean => {
    if (!target) return false;
    switch (target.type) {
      case "node": {
        const placed = layout?.nodes.find((n) => n.visual.id === target.id);
        if (placed?.visual.type === "symbol") {
          pin(target.id);
          compareNode(target.id);
          return true;
        }
        if (placed?.visual.type === "external") {
          explainExternal(placed.visual.external);
          return true;
        }
        return false;
      }
      case "row": {
        const placed = layout?.nodes.find((n) => n.visual.id === target.node);
        if (placed?.visual.type !== "symbol") return false;
        const row = placed.visual.rows.find((r) => r.id === target.row);
        if (!row) return false;
        if (row.nodeId) {
          // A module's function or value is a declaration of its own.
          pin(row.nodeId);
          compareNode(row.nodeId);
        } else {
          compareNode(placed.visual.id, { id: row.id, deleted: row.status === "deleted" });
        }
        return true;
      }
      case "group": {
        const placed = layout?.groups.find((g) => g.group.id === target.id);
        const module = placed?.group.moduleNode;
        if (!module || !diagram?.nodes.some((n) => n.id === module)) return false;
        pin(module);
        compareNode(module);
        return true;
      }
      default:
        return false;
    }
  };

  // Right-click, or the context-menu key on a focused element.
  const onContextMenu = (event: React.MouseEvent<HTMLDivElement>) => {
    if (compareAt(targetOf(event.target))) event.preventDefault();
  };

  const onClick = (event: React.MouseEvent<SVGSVGElement>) => {
    if (dragged.current) {
      dragged.current = false;
      return;
    }
    activate(targetOf(event.target));
  };

  const onKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    const current = viewRef.current.t;
    const step = event.shiftKey ? MOVE_KEY_STEP * 5 : MOVE_KEY_STEP;
    switch (event.key) {
      case "f":
      case "F":
        fitAll();
        break;
      case "+":
      case "=":
        zoomBy(ZOOM_STEP);
        break;
      case "-":
      case "_":
      case "−":
        zoomBy(1 / ZOOM_STEP);
        break;
      case "m":
      case "M":
        useArrangementStore.getState().setMoving(!moving);
        break;
      case "Escape":
        // A move in progress first, then the pin, then the dependency focus.
        setHover(null);
        if (drag.current?.node && ghost) {
          drag.current = null;
          setGhost(null);
          setPanning(false);
        } else if (pinned !== null) pin(null);
        else if (focus) clearFocus();
        break;
      case "ArrowLeft":
        if (!nudge(-step, 0)) apply({ ...current, x: current.x + PAN_KEY_STEP });
        break;
      case "ArrowRight":
        if (!nudge(step, 0)) apply({ ...current, x: current.x - PAN_KEY_STEP });
        break;
      case "ArrowUp":
        if (!nudge(0, -step)) apply({ ...current, y: current.y + PAN_KEY_STEP });
        break;
      case "ArrowDown":
        if (!nudge(0, step)) apply({ ...current, y: current.y - PAN_KEY_STEP });
        break;
      case "Enter":
      case " ": {
        const target = targetOf(event.target);
        if (!target) return;
        if (event.key === "Enter" && event.shiftKey) {
          if (!compareAt(target)) return;
        } else {
          activate(target);
        }
        break;
      }
      default:
        return;
    }
    event.preventDefault();
  };

  const pinnedOn = useMemo(() => pinnedTarget(layout, pinned), [layout, pinned]);
  const pinnedMember = useArchitectureStore((s) => s.pinnedMember);
  const pinnedRow = useMemo(
    () =>
      pinnedOn?.type === "row"
        ? { node: pinnedOn.node, row: pinnedOn.row }
        : pinnedOn?.type === "node" && pinnedMember
          ? { node: pinnedOn.id, row: pinnedMember }
          : null,
    [pinnedOn, pinnedMember],
  );
  const focusTarget = hover ?? pinnedOn;
  // A hovered history commit highlights its changes, unless the diagram has
  // its own hover, pin or focus, which it never replaces.
  const commitChanges = useCommitChanges(hoveredChanges);
  const commitMatch = useMemo(
    () => (commitChanges && diagram ? matchDiagram(diagram, commitChanges) : null),
    [commitChanges, diagram],
  );
  const commitHeld = focusTarget !== null || focus !== null;
  const highlight = useMemo(
    () =>
      focusTarget
        ? highlightOf(layout, focusTarget)
        : commitMatch && !commitHeld
          ? nodesHighlight(layout, commitMatch.nodes)
          : null,
    [layout, focusTarget, commitMatch, commitHeld],
  );
  const heat: Heat | null = useMemo(
    () =>
      heatOn && layout
        ? heatOf(
            layout.nodes.map((n) => n.visual),
            layout.edges.map((e) => e.edge),
            heatMetric,
          )
        : null,
    [heatOn, heatMetric, layout],
  );
  const tooltip: TooltipContent | null = useMemo(
    () => (hover && layout && diagram && !panning ? describe(hover, diagram, layout) : null),
    [hover, layout, diagram, panning],
  );

  const empty = emptyState(load, diagram, graph, filters.view);
  const layoutStatus = empty
    ? "empty"
    : !layout
      ? arranged?.error
        ? "error"
        : "pending"
      : arranging
        ? "pending"
        : layout.problems.length > 0
          ? "invalid"
          : "ok";

  // The export shows the diagram as displayed when the dialog opens.
  const [exportSource, setExportSource] = useState<ExportSource | null>(null);
  const updatesPaused = useMainStore((s) => s.live?.paused ?? false);
  const openExport = () => {
    if (!diagram || !layout) return;
    const { width, height } = sizeRef.current;
    const focusNode = focus ? diagram.nodes.find((n) => n.id === focus.nodeId) : undefined;
    setExportSource({
      diagram,
      layout,
      visible: width > 0 && height > 0 ? visibleWorld(viewRef.current.t, width, height) : null,
      heat,
      heatMetric: heatOn ? heatMetric : null,
      reduceDimming,
      view: { filters, focusName: focusNode ? focusNode.qualifiedName : null },
      revisions:
        session && result ? { repository: session.repository.displayName, base: result.base, target: result.target } : null,
      stale: arranging || load.status === "loading" || updatesPaused,
      measure,
    });
  };

  return (
    <div className="architecture">
      <ArchitectureToolbar
        graph={graph}
        diagram={diagram}
        overview={overviewShown}
        onZoomIn={() => zoomBy(ZOOM_STEP)}
        onZoomOut={() => zoomBy(1 / ZOOM_STEP)}
        onFit={fitAll}
        onExport={layout && !empty && diagram ? openExport : null}
      />
      {commitChanges && commitMatch ? (
        <p className="banner info commit-highlight" role="status">
          {t.history.highlighted(
            commitChanges.commit.slice(0, 7),
            commitMatch.nodes.size,
            commitMatch.unmatched.length + Math.max(0, commitChanges.total - commitChanges.components.length),
            commitHeld,
          )}
        </p>
      ) : null}
      <ArchitectureBanners
        diagram={diagram}
        layout={layout}
        arrangedError={arranged?.error ?? null}
        focusSize={hood?.nodes.size ?? 0}
        arrangement={arrangement}
      />
      <div className="diagram-stage">
      <div
        ref={containerRef}
        className={`diagram-canvas${reduceDimming ? " reduce-dimming" : ""}${moving ? " moving" : ""}`}
        aria-hidden={outlined || undefined}
        inert={outlined || undefined}
        tabIndex={0}
        role="group"
        aria-label={t.architecture.diagramLabel}
        aria-busy={layoutStatus === "pending"}
        data-layout={layoutStatus}
        data-error={arranged?.error ?? undefined}
        onKeyDown={onKeyDown}
        onContextMenu={onContextMenu}
      >
        {layout && !empty ? (
          <svg
            className={`diagram-svg${highlight ? " has-highlight" : ""}${view.rows ? "" : " no-rows"}`}
            width="100%"
            height="100%"
            onPointerDown={onPointerDown}
            onPointerMove={onPointerMove}
            onPointerUp={endDrag}
            onPointerCancel={endDrag}
            onPointerOver={onPointerOver}
            onPointerLeave={() => {
              setHover(null);
              setPointer(null);
            }}
            onClick={onClick}
          >
            <DiagramMarkers />
            <rect className="diagram-background" width="100%" height="100%" />
            <g transform={`translate(${view.t.x},${view.t.y}) scale(${view.t.k})`}>
              <DiagramLayers
                layout={layout}
                cull={view.cull}
                rows={view.rows}
                highlight={highlight}
                pinned={pinnedOn?.type === "node" ? pinnedOn.id : null}
                pinnedRow={pinnedRow}
                heat={heat}
                measure={measure}
              />
              {ghost ? (
                <rect
                  className="diagram-ghost"
                  x={ghost.node.x + ghost.dx}
                  y={ghost.node.y + ghost.dy}
                  width={ghost.node.width}
                  height={ghost.node.height}
                  rx={4}
                  aria-hidden="true"
                />
              ) : null}
            </g>
          </svg>
        ) : null}
        {empty ? <div className="empty-state diagram-overlay">{empty}</div> : null}
        {!empty && !layout ? (
          <div className="empty-state diagram-overlay" role="status">
            {arranged?.error ? (
              <p className="error-text">{t.architecture.layoutFailed}</p>
            ) : load.status === "loading" && !diagram ? (
              <p>
                <AnalysisProgressText load={load} />
              </p>
            ) : load.status === "error" && !diagram ? (
              <>
                <p className="error-text">{load.error.message}</p>
                <button
                  type="button"
                  onClick={() => sessionId && comparisonId !== null && void request(sessionId, comparisonId)}
                >
                  {t.common.retry}
                </button>
              </>
            ) : (
              <p>{t.architecture.laying}</p>
            )}
          </div>
        ) : null}
        {layout && !empty && (arranging || load.status === "loading") ? (
          <span className="badge stale diagram-stale">{t.architecture.stale}</span>
        ) : null}
        {heat && layout && !empty ? <HeatLegend heat={heat} /> : null}
        {tooltip && pointer ? <DiagramTooltip content={tooltip} x={pointer.x} y={pointer.y} /> : null}
        <div className="visually-hidden" role="status">
          {announcement}
        </div>
      </div>
      {outlined ? <OutlineView diagram={diagram} filters={filters} only={hood?.nodes} /> : null}
      </div>
      {exportSource ? <ExportDialog source={exportSource} onClose={() => setExportSource(null)} /> : null}
    </div>
  );
}

function emptyState(
  load: ArchitectureLoad,
  diagram: ArchitectureDiagram | null,
  graph: VisibleGraph | null,
  view: DiagramView,
): string | null {
  if (!diagram || !graph || load.status === "error") return null;
  if (diagram.baseCoverage.files + diagram.targetCoverage.files === 0) return t.architecture.noSource;
  if (graph.nodes.length > 0) return null;
  if (view === "changed") {
    return diagram.nodes.some((n) => n.status !== "unchanged") ? t.architecture.allFiltered : t.architecture.noChanges;
  }
  return graph.filteredNodes > 0 ? t.architecture.allFiltered : t.architecture.noComponents;
}

export function AnalysisProgressText({ load }: { load: ArchitectureLoad }) {
  if (load.status !== "loading") return null;
  const parts = (["base", "target"] as const).flatMap((side) => {
    const progress = load.progress[side];
    if (!progress) return [];
    return [
      t.architecture.progress(side, progress.phase, progress.done, progress.total),
    ];
  });
  return (
    <span>
      {t.architecture.analyzing}
      {parts.length ? <span className="muted"> {parts.join(" · ")}</span> : null}
    </span>
  );
}

function ArchitectureToolbar({
  graph,
  diagram,
  overview,
  onZoomIn,
  onZoomOut,
  onFit,
  onExport,
}: {
  graph: VisibleGraph | null;
  diagram: ArchitectureDiagram | null;
  overview: boolean;
  onZoomIn: () => void;
  onZoomOut: () => void;
  onFit: () => void;
  /** Opens the export dialog; `null` while there is nothing to export. */
  onExport: (() => void) | null;
}) {
  const filters = useArchitectureStore((s) => s.filters);
  const setView = useArchitectureStore((s) => s.setView);
  const setFilters = useArchitectureStore((s) => s.setFilters);
  const setCollapsed = useArchitectureStore((s) => s.setCollapsed);
  const levelLock = useArchitectureStore((s) => s.levelLock);
  const setLevelLock = useArchitectureStore((s) => s.setLevelLock);
  const settings = useMainStore((s) => s.settings);
  const updateSettings = useMainStore((s) => s.updateSettings);
  const presentation = useArchitectureStore((s) => s.presentation);
  const setPresentation = useArchitectureStore((s) => s.setPresentation);
  const languages = useMemo(
    () => [...new Set<SourceLanguage>(diagram?.nodes.map((n) => n.language) ?? [])].sort(),
    [diagram],
  );
  const toggle = <T,>(list: T[], item: T): T[] => (list.includes(item) ? list.filter((x) => x !== item) : [...list, item]);
  const tree = useMemo(() => groupTree(diagram?.groups ?? []), [diagram]);
  const activeFilters =
    filters.hiddenLanguages.length +
    filters.hiddenStatuses.length +
    filters.hiddenRelations.length +
    (filters.showExternals ? 0 : 1) +
    (filters.scopeGroup !== null ? 1 : 0) +
    (filters.path.trim() ? 1 : 0);

  return (
    <div className="diagram-toolbar" role="toolbar" aria-label={t.architecture.diagramLabel}>
      <div className="segmented" role="radiogroup" aria-label={t.architecture.outline.presentation}>
        {(["diagram", "outline"] as const).map((p) => (
          <button
            key={p}
            type="button"
            role="radio"
            aria-checked={presentation === p}
            className={presentation === p ? "active" : ""}
            onClick={() => setPresentation(p)}
          >
            {t.architecture.outline[p]}
          </button>
        ))}
      </div>
      <SearchBox />
      <GoToGroup />
      <div className="segmented" role="radiogroup" aria-label={t.architecture.viewLabel}>
        {VIEWS.map((v) => (
          <button
            key={v}
            type="button"
            role="radio"
            aria-checked={filters.view === v}
            className={filters.view === v ? "active" : ""}
            onClick={() => setView(v)}
          >
            {t.architecture.views[v]}
          </button>
        ))}
      </div>
      <details className="diagram-filters">
        <summary>
          {t.architecture.filters}
          {activeFilters > 0 ? <span className="chip subtle">{activeFilters}</span> : null}
        </summary>
        <div className="filter-popover">
          <fieldset>
            <legend>{t.architecture.scope.legend}</legend>
            <label className="filter-field">
              {t.architecture.scope.group}
              <select
                value={filters.scopeGroup ?? ""}
                disabled={tree.length === 0}
                onChange={(event) => setFilters({ scopeGroup: event.target.value || null })}
              >
                <option value="">{t.architecture.scope.allGroups}</option>
                {tree.map(({ group, depth }) => (
                  <option key={group.id} value={group.id}>
                    {`${"  ".repeat(depth)}${group.label}`}
                  </option>
                ))}
              </select>
            </label>
            {/* Remounted when the filter changes elsewhere (e.g. cleared by search). */}
            <PathFilter key={filters.path} value={filters.path} onCommit={(path) => setFilters({ path })} />
          </fieldset>
          {languages.length > 1 ? (
            <fieldset>
              <legend>{t.architecture.details.language}</legend>
              {languages.map((language) => (
                <label key={language} className="checkbox">
                  <input
                    type="checkbox"
                    checked={!filters.hiddenLanguages.includes(language)}
                    onChange={() => setFilters({ hiddenLanguages: toggle(filters.hiddenLanguages, language) })}
                  />
                  {t.architecture.languages[language]}
                </label>
              ))}
            </fieldset>
          ) : null}
          <fieldset>
            <legend>{t.architecture.details.status}</legend>
            {STATUSES.map((status) => (
              <label key={status} className="checkbox">
                <input
                  type="checkbox"
                  checked={!filters.hiddenStatuses.includes(status)}
                  onChange={() => setFilters({ hiddenStatuses: toggle(filters.hiddenStatuses, status) })}
                />
                {t.architecture.status[status]}
              </label>
            ))}
          </fieldset>
          <fieldset>
            <legend>{t.architecture.details.relations}</legend>
            {RELATIONS.map((kind) => (
              <label key={kind} className="checkbox">
                <input
                  type="checkbox"
                  checked={!filters.hiddenRelations.includes(kind)}
                  onChange={() => setFilters({ hiddenRelations: toggle(filters.hiddenRelations, kind) })}
                />
                {t.architecture.kinds[kind]}
              </label>
            ))}
            <label className="checkbox">
              <input
                type="checkbox"
                checked={filters.showExternals}
                onChange={() => {
                  setFilters({ showExternals: !filters.showExternals });
                  void updateSettings({ showExternalPlaceholders: !filters.showExternals });
                }}
              />
              {t.architecture.externals}
            </label>
          </fieldset>
          <fieldset>
            <legend>{t.architecture.display}</legend>
            <label className="checkbox">
              <input
                type="checkbox"
                checked={settings?.reduceDimming ?? false}
                disabled={!settings}
                onChange={() => void updateSettings({ reduceDimming: !settings?.reduceDimming })}
              />
              {t.architecture.reduceDimming}
            </label>
          </fieldset>
        </div>
      </details>
      <button
        type="button"
        onClick={() => diagram && setCollapsed(new Set(diagram.groups.filter((g) => !g.parent).map((g) => g.id)))}
        disabled={!diagram || diagram.groups.length === 0}
      >
        {t.architecture.collapseAll}
      </button>
      <button type="button" onClick={() => setCollapsed(new Set())} disabled={!diagram}>
        {t.architecture.expandAll}
      </button>
      <button
        type="button"
        aria-pressed={levelLock}
        onClick={() => setLevelLock(!levelLock)}
        title={t.architecture.levelLockHint}
      >
        {t.architecture.levelLock}
      </button>
      <button
        type="button"
        aria-pressed={settings?.heatMapEnabled ?? false}
        disabled={!settings}
        onClick={() => void updateSettings({ heatMapEnabled: !settings?.heatMapEnabled })}
      >
        {t.architecture.heat.toggle}
      </button>
      {settings?.heatMapEnabled ? (
        <select
          aria-label={t.architecture.heat.metricLabel}
          value={settings.heatMetric}
          onChange={(event) => void updateSettings({ heatMetric: event.target.value as HeatMetric })}
        >
          {HEAT_METRICS.map((metric) => (
            <option key={metric} value={metric}>
              {t.architecture.heat.metrics[metric]}
            </option>
          ))}
        </select>
      ) : null}
      <ArrangeControls graph={graph} />
      <span className="toolbar-spacer" />
      {overview ? <span className="chip subtle">{t.architecture.overview}</span> : null}
      {graph ? (
        <span className="muted small" aria-live="polite">
          {t.architecture.components(graph.shownNodes)}
          {graph.filteredNodes > 0 ? ` · ${t.architecture.hidden(graph.filteredNodes)}` : ""}
        </span>
      ) : null}
      <button type="button" onClick={onZoomOut} title={`${t.architecture.zoomOut} (−)`}>
        − <span className="visually-hidden">{t.architecture.zoomOut}</span>
      </button>
      <button type="button" onClick={onZoomIn} title={`${t.architecture.zoomIn} (+)`}>
        + <span className="visually-hidden">{t.architecture.zoomIn}</span>
      </button>
      <button type="button" onClick={onFit} title={`${t.architecture.fit} (F)`}>
        {t.architecture.fitShort}
      </button>
      <button type="button" onClick={onExport ?? undefined} disabled={!onExport} title={t.exportDiagram.openHint}>
        {t.exportDiagram.open}
      </button>
    </div>
  );
}

/** Move mode and the actions that give positions back to the automatic layout. */
function ArrangeControls({ graph }: { graph: VisibleGraph | null }) {
  const moving = useArrangementStore((s) => s.moving);
  const setMoving = useArrangementStore((s) => s.setMoving);
  const positions = useArrangementStore((s) => s.positions);
  const forget = useArrangementStore((s) => s.forget);
  const resetAll = useArrangementStore((s) => s.resetAll);
  const inView = useMemo(
    () => (graph ? graph.nodes.filter((n) => movable(n) && positions[n.id]).map((n) => n.id) : []),
    [graph, positions],
  );
  const saved = Object.keys(positions).length;
  return (
    <>
      <button
        type="button"
        aria-pressed={moving}
        disabled={!graph}
        onClick={() => setMoving(!moving)}
        title={`${t.architecture.arrange.moveHint} (M)`}
      >
        {t.architecture.arrange.move}
      </button>
      <button type="button" disabled={inView.length === 0} onClick={() => forget(inView)} title={t.architecture.arrange.autoHint}>
        {t.architecture.arrange.auto}
      </button>
      <button type="button" disabled={saved === 0} onClick={resetAll} title={t.architecture.arrange.resetHint}>
        {t.architecture.arrange.reset}
      </button>
    </>
  );
}

/** A path filter applied on Enter or when leaving the field, so typing does not re-lay out. */
function PathFilter({ value, onCommit }: { value: string; onCommit: (path: string) => void }) {
  const [draft, setDraft] = useState(value);
  const commit = (next: string) => {
    if (next.trim() !== value.trim()) onCommit(next.trim());
  };
  return (
    <label className="filter-field" title={t.architecture.scope.pathHint}>
      {t.architecture.scope.path}
      <input
        type="search"
        value={draft}
        spellCheck={false}
        onChange={(event) => {
          setDraft(event.target.value);
          // Clearing applies at once.
          if (!event.target.value) commit("");
        }}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            commit(draft);
          }
        }}
        onBlur={() => commit(draft)}
      />
    </label>
  );
}

function ArchitectureBanners({
  diagram,
  layout,
  arrangedError,
  focusSize,
  arrangement,
}: {
  diagram: ArchitectureDiagram | null;
  layout: DiagramLayout | null;
  arrangedError: string | null;
  focusSize: number;
  arrangement: Arrangement | null;
}) {
  const focus = useArchitectureStore((s) => s.focus);
  const clearFocus = useArchitectureStore((s) => s.clearFocus);
  const load = useArchitectureStore((s) => s.load);
  const revealNotice = useArchitectureStore((s) => s.revealNotice);
  const dismissRevealNotice = useArchitectureStore((s) => s.dismissRevealNotice);
  const pinNotice = useArchitectureStore((s) => s.pinNotice);
  const dismissPinNotice = useArchitectureStore((s) => s.dismissPinNotice);
  const budgetNotice = useArchitectureStore((s) => s.budgetNotice);
  const budget = useArchitectureStore((s) => s.budget);
  const dismissBudgetNotice = useArchitectureStore((s) => s.dismissBudgetNotice);
  if (!diagram) return null;
  const incomplete =
    diagram.baseCoverage.partial +
    diagram.baseCoverage.notAnalyzed +
    diagram.targetCoverage.partial +
    diagram.targetCoverage.notAnalyzed;
  const focused = focus ? diagram.nodes.find((n) => n.id === focus.nodeId) : undefined;
  return (
    <>
      {focus && focused ? (
        <div className="banner focus" role="status">
          <span>
            {t.architecture.focus.banner(focused.name, focus.direction, focus.depth, focusSize)}
          </span>
          <button type="button" onClick={clearFocus}>
            {t.architecture.focus.exit}
          </button>
        </div>
      ) : null}
      {revealNotice ? (
        <div className="banner info" role="status">
          <span>{t.architecture.search.revealed(revealNotice.join(", "))}</span>
          <button type="button" onClick={dismissRevealNotice}>
            {t.common.close}
          </button>
        </div>
      ) : null}
      {pinNotice ? (
        <div className="banner info" role="status">
          <span>{pinNotice}</span>
          <button type="button" onClick={dismissPinNotice}>
            {t.common.close}
          </button>
        </div>
      ) : null}
      {budgetNotice ? (
        <div className="banner info" role="status">
          <span>{t.architecture.budgetCollapsed(budgetNotice, budget)}</span>
          <button type="button" onClick={dismissBudgetNotice}>
            {t.common.close}
          </button>
        </div>
      ) : null}
      {load.status === "error" ? (
        <div className="banner error" role="alert">
          <span>{load.error.message}</span>
        </div>
      ) : null}
      {incomplete > 0 ? (
        <div className="banner warning" role="status">
          <span>{t.architecture.incomplete(incomplete)}</span>
        </div>
      ) : null}
      {diagram.limited ? (
        <div className="banner info" role="status">
          <span>{t.architecture.limited}</span>
        </div>
      ) : null}
      {layout && layout.problems.length > 0 ? (
        <div className="banner warning" role="status" title={layout.problems.join("\n")}>
          <span>{t.architecture.layoutProblems(layout.problems.length)}</span>
        </div>
      ) : null}
      {arrangedError && layout ? (
        <div className="banner error" role="alert">
          <span>{t.architecture.layoutFailed}</span>
        </div>
      ) : null}
      <ArrangementBanners arrangement={arrangement} />
    </>
  );
}

/** Move mode, positions that no longer fit, an undoable reset and save failures. */
function ArrangementBanners({ arrangement }: { arrangement: Arrangement | null }) {
  const moving = useArrangementStore((s) => s.moving);
  const setMoving = useArrangementStore((s) => s.setMoving);
  const forget = useArrangementStore((s) => s.forget);
  const undo = useArrangementStore((s) => s.undo);
  const undoReset = useArrangementStore((s) => s.undoReset);
  const dismissUndo = useArrangementStore((s) => s.dismissUndo);
  const error = useArrangementStore((s) => s.error);
  const dismissError = useArrangementStore((s) => s.dismissError);
  const [dismissed, setDismissed] = useState<string | null>(null);
  const adjusted = arrangement?.adjusted ?? [];
  const rejected = arrangement?.rejected ?? [];
  const conflicting = [...adjusted, ...rejected];
  const conflictKey = conflicting.join("\n");
  return (
    <>
      {moving ? (
        <div className="banner info" role="status">
          <span>{t.architecture.arrange.moving}</span>
          <button type="button" onClick={() => setMoving(false)}>
            {t.architecture.arrange.done}
          </button>
        </div>
      ) : null}
      {conflicting.length > 0 && conflictKey !== dismissed ? (
        <div className="banner warning" role="status">
          <span>{t.architecture.arrange.conflicts(adjusted.length, rejected.length)}</span>
          <button type="button" onClick={() => forget(conflicting)}>
            {t.architecture.arrange.useAutomatic}
          </button>
          <button type="button" onClick={() => setDismissed(conflictKey)}>
            {t.common.close}
          </button>
        </div>
      ) : null}
      {undo ? (
        <div className="banner info" role="status">
          <span>{t.architecture.arrange.resetDone(undo.count)}</span>
          <button type="button" onClick={undoReset}>
            {t.architecture.arrange.undo}
          </button>
          <button type="button" onClick={dismissUndo}>
            {t.common.close}
          </button>
        </div>
      ) : null}
      {error ? (
        <div className="banner error" role="alert">
          <span>{error}</span>
          <button type="button" onClick={dismissError}>
            {t.common.close}
          </button>
        </div>
      ) : null}
    </>
  );
}

function DiagramTooltip({ content, x, y }: { content: TooltipContent; x: number; y: number }) {
  const ref = useRef<HTMLDivElement>(null);
  // Flip and clamp inside the canvas once the tooltip's size is known.
  useLayoutEffect(() => {
    const element = ref.current;
    const parent = element?.parentElement;
    if (!element || !parent) return;
    const width = element.offsetWidth;
    const height = element.offsetHeight;
    const room = { width: parent.clientWidth, height: parent.clientHeight };
    let left = x + 14;
    let top = y + 16;
    if (left + width > room.width - 4) left = Math.max(4, x - width - 14);
    if (top + height > room.height - 4) top = Math.max(4, y - height - 12);
    element.style.left = `${left}px`;
    element.style.top = `${top}px`;
  });
  return (
    <div ref={ref} className="diagram-tooltip" role="tooltip">
      <div className="tooltip-title">
        {content.status && content.status !== "unchanged" ? (
          <span className={`status-badge status-${content.status}`} aria-hidden="true">
            {t.architecture.badge[content.status]}
          </span>
        ) : null}
        <strong>{content.title}</strong>
      </div>
      {content.subtitle ? <div className="muted small">{content.subtitle}</div> : null}
      {content.code ? <code className="tooltip-code">{content.code}</code> : null}
      {content.lines.map((line) => (
        <div key={line} className="small">
          {line}
        </div>
      ))}
    </div>
  );
}

function HeatLegend({ heat }: { heat: Heat }) {
  const title = t.architecture.heat.legend(t.architecture.heat.metrics[heat.metric]);
  return (
    <div className="heat-legend" role="note" aria-label={title}>
      <strong className="small">{title}</strong>
      {heat.values.size === 0 ? (
        <div className="small">{t.architecture.heat.none}</div>
      ) : (
        <div className="heat-scale small">
          <span>{formatNumber(heat.min)}</span>
          <span className="heat-gradient" aria-hidden="true" />
          <span>{formatNumber(heat.max)}</span>
        </div>
      )}
      <div className="heat-swatches small">
        <span className="heat-swatch" aria-hidden="true" /> {t.architecture.heat.faded}
      </div>
      <div className="muted small">{t.architecture.heat.scope}</div>
      <div className="muted small">{t.architecture.heat.states}</div>
    </div>
  );
}
