import { describe, expect, it } from "vitest";

import { layoutDiagram } from "./layout";
import type { TextMeasure } from "./measure";
import { DEFAULT_FILTERS, overviewGroups, visibleGraph, withinBudget } from "./model";
import { AGGREGATE_THRESHOLD, OVERVIEW_MAX_ZOOM, anchorAt, locate, zoomedOut } from "./semantic";
import { diagram, group, node } from "./testDiagram";

const measure: TextMeasure = (text) => text.length * 7;

/** Two packages of two modules with `perModule` classes each. */
function model(perModule: number) {
  const groups = [group("p1", { kind: "package" }), group("p2", { kind: "package" })];
  const nodes = [];
  for (const pkg of ["p1", "p2"]) {
    for (const m of ["a", "b"]) {
      const module = `${pkg}/${m}`;
      groups.push(group(`module:${module}`, { parent: pkg }));
      for (let i = 0; i < perModule; i += 1) nodes.push(node(`${module}#class:C${i}`, { group: `module:${module}` }));
    }
  }
  return diagram({ groups, nodes });
}

describe("zoomedOut", () => {
  it("switches to the overview below the threshold, with hysteresis", () => {
    expect(zoomedOut(0.5, false)).toBe(false);
    expect(zoomedOut(AGGREGATE_THRESHOLD, false)).toBe(false);
    expect(zoomedOut(0.37, false)).toBe(true);
    expect(zoomedOut(AGGREGATE_THRESHOLD, true)).toBe(true);
    expect(zoomedOut(0.43, true)).toBe(false);
    expect(zoomedOut(OVERVIEW_MAX_ZOOM, true)).toBe(true);
  });
});

describe("overviewGroups", () => {
  it("is the first level that splits the model", () => {
    expect([...overviewGroups(model(1), DEFAULT_FILTERS)].sort()).toEqual(["p1", "p2"]);
  });

  it("is empty when no level splits it", () => {
    const single = diagram({ groups: [group("only")], nodes: [node("x", { group: "only" }), node("y", { group: "only" })] });
    expect(overviewGroups(single, DEFAULT_FILTERS).size).toBe(0);
  });
});

describe("withinBudget", () => {
  it("leaves a diagram within budget alone", () => {
    expect(withinBudget(model(2), DEFAULT_FILTERS, new Set(), 100).size).toBe(0);
  });

  it("collapses the deepest groups first, largest first, until the budget is met", () => {
    const m = model(5);
    // 20 boxes; collapsing two modules gives 12.
    const collapsed = withinBudget(m, DEFAULT_FILTERS, new Set(), 12);
    expect(collapsed.size).toBe(2);
    expect([...collapsed].every((id) => id.startsWith("module:"))).toBe(true);
    expect(visibleGraph(m, DEFAULT_FILTERS, collapsed).nodes.length).toBeLessThanOrEqual(12);
  });

  it("moves up a level when modules are not enough, and keeps requested groups open", () => {
    const m = model(5);
    const collapsed = withinBudget(m, DEFAULT_FILTERS, new Set(), 2);
    expect([...collapsed].filter((id) => !id.startsWith("module:")).sort()).toEqual(["p1", "p2"]);

    const kept = withinBudget(m, DEFAULT_FILTERS, new Set(), 2, new Set(["p1", "module:p1/a"]));
    expect(kept.has("module:p1/a")).toBe(false);
    expect(kept.has("p1")).toBe(false);
    // Over budget rather than hiding what must stay open: nothing is dropped.
    expect(visibleGraph(m, DEFAULT_FILTERS, kept).nodes.length).toBeGreaterThan(2);
  });
});

describe("anchors", () => {
  it("finds the box under a point and locates it in the overview and back", async () => {
    const m = model(2);
    const full = await layoutDiagram(visibleGraph(m, DEFAULT_FILTERS, new Set()), measure);
    const target = full.nodes.find((n) => n.visual.id === "p2/b#class:C1");
    expect(target).toBeDefined();
    const anchor = anchorAt(full, { x: (target?.x ?? 0) + 5, y: (target?.y ?? 0) + 5 });
    expect(anchor).toEqual({ kind: "node", id: "p2/b#class:C1" });

    const overview = await layoutDiagram(visibleGraph(m, DEFAULT_FILTERS, new Set(["p1", "p2"])), measure);
    const there = locate(overview, anchor ?? { kind: "node", id: "" }, m);
    const aggregate = overview.nodes.find((n) => n.visual.id === "p2");
    expect(there).toBe(aggregate);

    const back = anchorAt(overview, { x: (aggregate?.x ?? 0) + 2, y: (aggregate?.y ?? 0) + 2 });
    expect(back).toEqual({ kind: "node", id: "p2" });
    expect(locate(full, back ?? { kind: "node", id: "" }, m)).toBe(full.groups.find((g) => g.group.id === "p2"));
  });

  it("falls back to the nearest box away from everything", async () => {
    const m = model(1);
    const full = await layoutDiagram(visibleGraph(m, DEFAULT_FILTERS, new Set()), measure);
    expect(anchorAt(full, { x: -1000, y: -1000 })?.kind).toBe("node");
  });
});
