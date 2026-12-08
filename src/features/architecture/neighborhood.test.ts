import { describe, expect, it } from "vitest";

import { DEFAULT_FILTERS, visibleGraph } from "./model";
import { neighborhood } from "./neighborhood";
import { diagram, edge, external, node } from "./testDiagram";

// a → b → c → a (a cycle), d → a, b → e (association), a → library
const model = diagram({
  nodes: ["a", "b", "c", "d", "e", "f"].map((id) => node(id)),
  externals: [external("lib/X", "lib")],
  edges: [
    edge("a", "b"),
    edge("b", "c"),
    edge("c", "a"),
    edge("d", "a"),
    edge("b", "e", { kind: "association" }),
    edge("a", "lib/X", { external: true }),
  ],
});

const sorted = (set: ReadonlySet<string>) => [...set].sort();

describe("neighborhood", () => {
  it("follows both directions to the requested depth", () => {
    expect(sorted(neighborhood(model, DEFAULT_FILTERS, { nodeId: "a", direction: "both", depth: 1 }).nodes)).toEqual([
      "a",
      "b",
      "c",
      "d",
    ]);
    const two = neighborhood(model, DEFAULT_FILTERS, { nodeId: "a", direction: "both", depth: 2 });
    expect(sorted(two.nodes)).toEqual(["a", "b", "c", "d", "e"]);
    expect(two.distance.get("e")).toBe(2);
  });

  it("follows one direction, ending on cycles", () => {
    expect(sorted(neighborhood(model, DEFAULT_FILTERS, { nodeId: "a", direction: "outgoing", depth: "all" }).nodes)).toEqual(
      ["a", "b", "c", "e"],
    );
    expect(sorted(neighborhood(model, DEFAULT_FILTERS, { nodeId: "a", direction: "incoming", depth: "all" }).nodes)).toEqual(
      ["a", "b", "c", "d"],
    );
  });

  it("uses only the relationships the filters show", () => {
    const filters = { ...DEFAULT_FILTERS, hiddenRelations: ["association" as const] };
    expect(sorted(neighborhood(model, filters, { nodeId: "b", direction: "outgoing", depth: 1 }).nodes)).toEqual([
      "b",
      "c",
    ]);
  });

  it("draws only the neighborhood, counting what it leaves out", () => {
    const hood = neighborhood(model, DEFAULT_FILTERS, { nodeId: "d", direction: "outgoing", depth: 1 });
    const graph = visibleGraph(model, DEFAULT_FILTERS, new Set(), hood.nodes);
    expect(graph.nodes.map((n) => n.id).sort()).toEqual(["a", "d", "lib/X"]);
    expect(graph.outsideFocus).toBe(4);
    expect(graph.filteredNodes).toBe(0);
  });
});
