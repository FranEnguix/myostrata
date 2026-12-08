import { describe, expect, it } from "vitest";

import { heatOf, metricValue } from "./heat";
import { DEFAULT_FILTERS, visibleGraph } from "./model";
import { diagram, edge, group, node } from "./testDiagram";

const model = diagram({
  groups: [group("g")],
  nodes: [
    node("hot", { group: "g", status: "modified", lines: { added: 8, removed: 2 }, membersChanged: 2 }),
    node("warm", { group: "g", status: "relocated", lines: { added: 1, removed: 1 } }),
    // Changed only through a relationship: zero lines, still Modified.
    node("structural", { group: "g", status: "modified", structural: true, lines: { added: 0, removed: 0 }, edgesAdded: 1 }),
    node("calm", { group: "g" }),
    node("new", { group: "g", status: "added", lines: { added: 40, removed: 0 } }),
    node("gone", { group: "g", status: "deleted", lines: { added: 0, removed: 30 } }),
    node("unsure", { group: "g", status: "unknown" }),
  ],
  edges: [
    edge("calm", "structural", { status: "added" }),
    edge("calm", "structural", { kind: "association" }),
    edge("hot", "calm"),
  ],
});

function heat(metric: "changedLines" | "changedMembers" | "changedRelations") {
  const graph = visibleGraph(model, DEFAULT_FILTERS, new Set());
  return heatOf(graph.nodes, graph.edges, metric);
}

describe("heatOf", () => {
  it("scales matched changed declarations linearly and leaves added, deleted and unknown out", () => {
    const lines = heat("changedLines");
    expect([...lines.values.entries()].sort()).toEqual([
      ["hot", 10],
      ["warm", 2],
    ]);
    expect(lines.ratios.get("hot")).toBe(1);
    expect(lines.ratios.get("warm")).toBeCloseTo(0.2);
    expect(lines.min).toBe(2);
    expect(lines.max).toBe(10);
    expect([...lines.faded].sort()).toEqual(["calm", "structural"]);
    for (const id of ["new", "gone", "unsure"]) {
      expect(lines.values.has(id)).toBe(false);
      expect(lines.faded.has(id)).toBe(false);
    }
  });

  it("fades only unchanged relationships between faded declarations", () => {
    const lines = heat("changedLines");
    const graph = visibleGraph(model, DEFAULT_FILTERS, new Set());
    const faded = graph.edges.filter((e) => lines.fadedEdges.has(e.id)).map((e) => `${e.kind}:${e.status}`);
    expect(faded).toEqual(["association:unchanged"]);
  });

  it("measures members and relations, and reports no values without dividing by zero", () => {
    expect([...heat("changedMembers").values.entries()]).toEqual([["hot", 2]]);
    expect([...heat("changedRelations").values.entries()]).toEqual([["structural", 1]]);
    const none = heatOf([], [], "changedLines");
    expect(none.values.size).toBe(0);
    expect(none.min).toBe(0);
    expect(none.max).toBe(0);
  });

  it("treats unknown line counts as unknown, not zero", () => {
    expect(metricValue(node("x", { status: "modified", lines: null }), "changedLines")).toBeNull();
    expect(metricValue(node("x"), "changedLines")).toBe(0);
  });
});
