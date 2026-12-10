import { describe, expect, it } from "vitest";

import { layoutDiagram, MODEL_ORDER_LIMIT, toElk, validateLayout, type DiagramLayout } from "./layout";
import type { TextMeasure } from "./measure";
import { DEFAULT_FILTERS, visibleGraph } from "./model";
import { diagram, edge, external, group, member, node } from "./testDiagram";

const measure: TextMeasure = (text) => text.length * 7;

const model = diagram({
  groups: [
    group("pkg", { kind: "package" }),
    group("module:a.py#", { parent: "pkg", module: "a.py#" }),
    group("module:b.py#", { parent: "pkg", module: "b.py#" }),
  ],
  nodes: [
    node("a.py#", { kind: "module", group: "module:a.py#" }),
    node("a.py#fn:make", { kind: "function", parent: "a.py#", group: "module:a.py#" }),
    node("a.py#class:User", {
      group: "module:a.py#",
      members: [member("field:name"), member("method:rename", { kind: "method" })],
    }),
    node("b.py#class:Admin", { group: "module:b.py#", status: "added" }),
    node("b.py#class:Audit", { group: "module:b.py#" }),
  ],
  externals: [external("external:python:requests/Session", "requests")],
  edges: [
    edge("b.py#class:Admin", "a.py#class:User", { kind: "generalization" }),
    edge("a.py#fn:make", "a.py#class:User"),
    edge("b.py#class:Audit", "b.py#class:Admin", { kind: "association", label: "subject" }),
    edge("a.py#class:User", "external:python:requests/Session", { external: true }),
  ],
});

describe("layoutDiagram", () => {
  it("places every component inside its frames without overlaps", async () => {
    const graph = visibleGraph(model, DEFAULT_FILTERS, new Set());
    const layout = await layoutDiagram(graph, measure);
    expect(layout.problems).toEqual([]);
    expect(layout.nodes.map((n) => n.visual.id).sort()).toEqual(graph.nodes.map((n) => n.id).sort());
    expect(layout.edges).toHaveLength(graph.edges.length);
    expect(layout.edges.find((e) => e.edge.label === "subject")?.label?.text).toBe("subject");
    // Nested frames come after their parents, for drawing order.
    const order = layout.groups.map((g) => g.group.id);
    expect(order.indexOf("pkg")).toBeLessThan(order.indexOf("module:a.py#"));
  });

  it("is deterministic", async () => {
    const graph = visibleGraph(model, DEFAULT_FILTERS, new Set());
    const strip = (layout: DiagramLayout) =>
      JSON.stringify([layout.nodes.map((n) => [n.visual.id, n.x, n.y]), layout.edges.map((e) => e.points)]);
    expect(strip(await layoutDiagram(graph, measure))).toBe(strip(await layoutDiagram(graph, measure)));
  });
});

describe("validateLayout", () => {
  it("reports overlapping boxes and components outside their frames", async () => {
    const graph = visibleGraph(model, DEFAULT_FILTERS, new Set());
    const layout = await layoutDiagram(graph, measure);
    const [first, second] = layout.nodes;
    if (!first || !second) throw new Error("expected two nodes");
    const broken: DiagramLayout = {
      ...layout,
      nodes: [{ ...first }, { ...second, x: first.x, y: first.y }, ...layout.nodes.slice(2)],
    };
    const problems = validateLayout(broken, graph);
    expect(problems.some((p) => p.includes("overlap"))).toBe(true);
    const moved: DiagramLayout = {
      ...layout,
      nodes: layout.nodes.map((n) => (n.visual.id === "b.py#class:Audit" ? { ...n, x: -10_000 } : n)),
    };
    expect(validateLayout(moved, graph).some((p) => p.includes("outside its group"))).toBe(true);
  });
});

describe("toElk", () => {
  it("keeps the model order up to its limit and leaves larger diagrams to ELK", () => {
    const order = (count: number) => {
      const model = diagram({
        groups: [group("module:a.py#", { module: "a.py#" })],
        nodes: Array.from({ length: count }, (_, i) => node(`a.py#class:C${i}`, { group: "module:a.py#" })),
        edges: [],
      });
      const input = toElk(visibleGraph(model, DEFAULT_FILTERS, new Set()), (text) => text.length * 7);
      return input.graph.layoutOptions?.["elk.layered.considerModelOrder.strategy"];
    };
    expect(order(MODEL_ORDER_LIMIT)).toBe("NODES_AND_EDGES");
    expect(order(MODEL_ORDER_LIMIT + 1)).toBe("NONE");
  });
});
