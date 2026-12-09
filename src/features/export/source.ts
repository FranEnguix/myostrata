/**
 * What an export draws: the complete-architecture layout (laid out apart
 * from the user's view) and the lines that describe the scope, warn about
 * incomplete results, and, on request only, name the repository and
 * revisions.
 */
import { t } from "../../i18n/en-US";
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import type { EndpointLabel } from "../../types/generated/EndpointLabel";
import type { HeatMetric } from "../../types/generated/HeatMetric";
import { heatOf, type Heat } from "../architecture/heat";
import { LayoutRunner, layoutDiagram, type DiagramLayout } from "../architecture/layout";
import type { TextMeasure } from "../architecture/measure";
import { DEFAULT_FILTERS, visibleGraph, type DiagramFilters } from "../architecture/model";

export type ExportScope = "current" | "visible" | "complete";

/** Most boxes laid out for a complete-architecture export. */
export const COMPLETE_LIMIT = 3000;

/** Everything: both versions, every state, language, relationship and placeholder. */
export const COMPLETE_FILTERS: DiagramFilters = { ...DEFAULT_FILTERS, view: "combined", showExternals: true };

export type CompleteLayout =
  { status: "tooLarge"; count: number } | { status: "ready"; layout: DiagramLayout; heat: Heat | null };

/**
 * Lays out the complete architecture with every group expanded, in its own
 * worker so the main view's layout is never interrupted.
 */
export async function completeLayout(
  diagram: ArchitectureDiagram,
  measure: TextMeasure,
  runner: LayoutRunner,
  heatMetric: HeatMetric | null,
): Promise<CompleteLayout> {
  const graph = visibleGraph(diagram, COMPLETE_FILTERS, new Set());
  if (graph.nodes.length > COMPLETE_LIMIT) return { status: "tooLarge", count: graph.nodes.length };
  const layout = await layoutDiagram(graph, measure, runner);
  return { status: "ready", layout, heat: heatMetric ? heatOf(graph.nodes, graph.edges, heatMetric) : null };
}

export interface ViewState {
  filters: DiagramFilters;
  /** The declaration whose dependencies alone are shown, if any. */
  focusName: string | null;
}

/** What the export shows, for the legend. */
export function scopeLines(
  scope: ExportScope,
  diagram: ArchitectureDiagram,
  view: ViewState,
  layout: DiagramLayout,
): string[] {
  if (scope === "complete") return [t.exportDiagram.scopeLine.complete];
  const { filters } = view;
  const lines = [t.exportDiagram.scopeLine[scope](t.architecture.views[filters.view])];
  const parts: string[] = [];
  const list = (names: string[]) => names.join(", ");
  if (filters.hiddenStatuses.length) {
    parts.push(t.exportDiagram.hiddenStatuses(list(filters.hiddenStatuses.map((s) => t.architecture.status[s]))));
  }
  if (filters.hiddenLanguages.length) {
    parts.push(t.exportDiagram.hiddenLanguages(list(filters.hiddenLanguages.map((l) => t.architecture.languages[l]))));
  }
  if (filters.hiddenRelations.length) {
    parts.push(t.exportDiagram.hiddenRelations(list(filters.hiddenRelations.map((k) => t.architecture.kinds[k]))));
  }
  if (!filters.showExternals) parts.push(t.exportDiagram.noExternals);
  if (filters.scopeGroup !== null) {
    const group = diagram.groups.find((g) => g.id === filters.scopeGroup);
    parts.push(t.exportDiagram.inGroup(group?.label ?? filters.scopeGroup));
  }
  if (filters.path.trim()) parts.push(t.exportDiagram.pathContains(filters.path.trim()));
  if (parts.length) lines.push(t.exportDiagram.filtered(parts.join("; ")));
  if (view.focusName) lines.push(t.exportDiagram.focus(view.focusName));
  const collapsed = layout.nodes.filter((n) => n.visual.type === "aggregate").length;
  if (collapsed) lines.push(t.exportDiagram.collapsed(collapsed));
  return lines;
}

/** Incomplete analysis or layout, shown in every export it applies to. */
export function warningLines(diagram: ArchitectureDiagram, layout: DiagramLayout): string[] {
  const lines: string[] = [];
  const incomplete =
    diagram.baseCoverage.partial +
    diagram.baseCoverage.notAnalyzed +
    diagram.targetCoverage.partial +
    diagram.targetCoverage.notAnalyzed;
  if (incomplete > 0) lines.push(t.architecture.incomplete(incomplete));
  if (diagram.limited) lines.push(t.architecture.limited);
  if (layout.problems.length > 0) lines.push(t.exportDiagram.layoutProblems);
  return lines;
}

export function endpointText(label: EndpointLabel): string {
  const short = label.commit?.slice(0, 7);
  return short && short !== label.title ? `${label.title} ${short}` : label.title;
}

export interface Revisions {
  repository: string;
  base: EndpointLabel;
  target: EndpointLabel;
}

/** Repository, revisions and date: only when the user asks for metadata. */
export function metadataLines(revisions: Revisions, now: Date): string[] {
  return [
    t.exportDiagram.repository(revisions.repository),
    t.exportDiagram.base(endpointText(revisions.base)),
    t.exportDiagram.target(endpointText(revisions.target)),
    t.exportDiagram.generated(now.toLocaleString("en-US", { dateStyle: "medium", timeStyle: "short" })),
  ];
}
