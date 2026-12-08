import { beforeAll, describe, expect, it } from "vitest";

import { GAP, applyArrangement, freeSpot, route, savedPosition, type Positions } from "./arrange";
import { GROUP_PADDING, ROOT_PADDING, layoutDiagram, type DiagramLayout, type Rect } from "./layout";
import type { TextMeasure } from "./measure";
import { DEFAULT_FILTERS, visibleGraph, type VisibleGraph } from "./model";
import { intersects } from "./viewport";
import { diagram, edge, group, node } from "./testDiagram";

const measure: TextMeasure = (text) => text.length * 7;

const model = diagram({
  groups: [
    group("pkg", { kind: "package" }),
    group("module:a.py#", { parent: "pkg", module: "a.py#" }),
    group("module:b.py#", { parent: "pkg", module: "b.py#" }),
  ],
  nodes: [
    node("a.py#class:User", { group: "module:a.py#" }),
    node("a.py#class:Group", { group: "module:a.py#" }),
    node("b.py#class:Admin", { group: "module:b.py#" }),
    node("b.py#class:Audit", { group: "module:b.py#" }),
    node("top.py#class:Main", { group: "missing" }),
  ],
  edges: [
    edge("b.py#class:Admin", "a.py#class:User", { kind: "generalization" }),
    edge("b.py#class:Audit", "b.py#class:Admin", { kind: "association", label: "subject" }),
    edge("top.py#class:Main", "a.py#class:Group"),
  ],
});

let graph: VisibleGraph;
let base: DiagramLayout;

beforeAll(async () => {
  graph = visibleGraph(model, DEFAULT_FILTERS, new Set());
  base = await layoutDiagram(graph, measure);
});

const placedNode = (layout: DiagramLayout, id: string) => {
  const found = layout.nodes.find((n) => n.visual.id === id);
  if (!found) throw new Error(`no node ${id}`);
  return found;
};
const frame = (layout: DiagramLayout, id: string) => {
  const found = layout.groups.find((g) => g.group.id === id);
  if (!found) throw new Error(`no group ${id}`);
  return found;
};
const geometry = (layout: DiagramLayout) =>
  JSON.stringify([
    layout.nodes.map((n) => [n.visual.id, n.x, n.y]),
    layout.groups.map((g) => [g.group.id, g.x, g.y, g.width, g.height]),
    layout.edges.map((e) => e.points),
  ]);
const orthogonal = (layout: DiagramLayout) =>
  layout.edges.every((e) => e.points.every((p, i) => i === 0 || p.x === e.points[i - 1]?.x || p.y === e.points[i - 1]?.y));

describe("applyArrangement", () => {
  it("leaves the automatic layout alone without positions for this view", () => {
    expect(base.problems).toEqual([]);
    expect(applyArrangement(base, {}, graph).layout).toBe(base);
    const elsewhere: Positions = { "z.py#class:Gone": { frame: null, dx: 50, dy: 50 } };
    expect(applyArrangement(base, elsewhere, graph).layout).toBe(base);
  });

  it("places a component where it was saved within its group", () => {
    const audit = placedNode(base, "b.py#class:Audit");
    const admin = placedNode(base, "b.py#class:Admin");
    const module = frame(base, "module:b.py#");
    // Beside Admin, at Admin's height: inside the frame's width only if it grows.
    const dx = admin.x - module.x + admin.width + 40;
    const dy = admin.y - module.y;
    const result = applyArrangement(base, { [audit.visual.id]: { frame: "module:b.py#", dx, dy } }, graph);
    expect(result.layout.problems).toEqual([]);
    expect(result.adjusted).toEqual([]);
    expect(result.rejected).toEqual([]);
    const grownFrame = frame(result.layout, "module:b.py#");
    const moved = placedNode(result.layout, audit.visual.id);
    expect(moved.x - grownFrame.x).toBe(dx);
    expect(moved.y - grownFrame.y).toBe(dy);
    expect(moved.x + moved.width + GROUP_PADDING.right).toBeLessThanOrEqual(grownFrame.x + grownFrame.width + 0.5);
    expect(result.placed.get(audit.visual.id)).toEqual({ frame: "module:b.py#", dx, dy });
    expect(orthogonal(result.layout)).toBe(true);
    // The base layout is not modified.
    expect(placedNode(base, audit.visual.id).x).toBe(audit.x);
  });

  it("grows frames and moves their neighbors instead of overlapping them", () => {
    const module = frame(base, "module:b.py#");
    const far = module.width + 600;
    const result = applyArrangement(base, { "b.py#class:Audit": { frame: "module:b.py#", dx: far, dy: module.height + 300 } }, graph);
    expect(result.layout.problems).toEqual([]);
    expect(result.layout.width).toBeGreaterThan(base.width);
    expect(result.layout.height).toBeGreaterThan(base.height);
    expect(frame(result.layout, "pkg").width).toBeGreaterThan(frame(base, "pkg").width);
    expect(orthogonal(result.layout)).toBe(true);
  });

  it("moves a position that overlaps another component to the nearest free place", () => {
    const admin = placedNode(base, "b.py#class:Admin");
    const module = frame(base, "module:b.py#");
    const result = applyArrangement(
      base,
      { "b.py#class:Audit": { frame: "module:b.py#", dx: admin.x - module.x, dy: admin.y - module.y } },
      graph,
    );
    expect(result.layout.problems).toEqual([]);
    expect(result.adjusted).toEqual(["b.py#class:Audit"]);
    const audit = placedNode(result.layout, "b.py#class:Audit");
    const padded: Rect = { x: audit.x - GAP + 1, y: audit.y - GAP + 1, width: audit.width + 2 * GAP - 2, height: audit.height + 2 * GAP - 2 };
    expect(intersects(padded, placedNode(result.layout, "b.py#class:Admin"))).toBe(false);
  });

  it("clamps positions to the content area and rejects positions from another group", () => {
    const result = applyArrangement(
      base,
      {
        "a.py#class:User": { frame: "module:a.py#", dx: -500, dy: -500 },
        "b.py#class:Admin": { frame: "module:a.py#", dx: 30, dy: 50 },
      },
      graph,
    );
    expect(result.rejected).toEqual(["b.py#class:Admin"]);
    expect(result.layout.problems).toEqual([]);
    const placed = result.placed.get("a.py#class:User");
    expect(placed?.dx).toBeGreaterThanOrEqual(GROUP_PADDING.left);
    expect(placed?.dy).toBeGreaterThanOrEqual(GROUP_PADDING.top);
  });

  it("places top-level components relative to the diagram", () => {
    const main = placedNode(base, "top.py#class:Main");
    expect(main.visual.type === "symbol" && main.visual.group).toBeNull();
    const result = applyArrangement(
      base,
      { "top.py#class:Main": { frame: null, dx: base.width + 100, dy: ROOT_PADDING.top } },
      graph,
    );
    expect(result.layout.problems).toEqual([]);
    expect(result.adjusted).toEqual([]);
    expect(placedNode(result.layout, "top.py#class:Main").x).toBe(base.width + 100);
    expect(result.layout.width).toBeGreaterThanOrEqual(base.width + 100 + main.width + ROOT_PADDING.right);
  });

  it("is deterministic and stable when its own result is saved again", () => {
    const module = frame(base, "module:a.py#");
    const positions: Positions = {
      "a.py#class:User": { frame: "module:a.py#", dx: module.width + 80, dy: 50 },
      "a.py#class:Group": { frame: "module:a.py#", dx: 20, dy: module.height + 40 },
      "b.py#class:Audit": { frame: "module:b.py#", dx: 400, dy: 45 },
    };
    const first = applyArrangement(base, positions, graph);
    expect(first.layout.problems).toEqual([]);
    expect(geometry(applyArrangement(base, positions, graph).layout)).toBe(geometry(first.layout));
    const again = applyArrangement(base, Object.fromEntries(first.placed), graph);
    expect(again.adjusted).toEqual([]);
    expect(geometry(again.layout)).toBe(geometry(first.layout));
  });
});

describe("savedPosition", () => {
  it("records a position relative to the frame, within its content area", () => {
    const user = placedNode(base, "a.py#class:User");
    const module = frame(base, "module:a.py#");
    expect(savedPosition(base, user.visual, { x: module.x + 100.4, y: module.y + 60.6 })).toEqual({
      frame: "module:a.py#",
      dx: 100,
      dy: 61,
    });
    expect(savedPosition(base, user.visual, { x: module.x - 50, y: module.y })).toEqual({
      frame: "module:a.py#",
      dx: GROUP_PADDING.left,
      dy: GROUP_PADDING.top,
    });
    const main = placedNode(base, "top.py#class:Main");
    expect(savedPosition(base, main.visual, { x: 300, y: 10 })).toEqual({ frame: null, dx: 300, dy: ROOT_PADDING.top });
  });
});

describe("freeSpot", () => {
  const size = { width: 100, height: 40 };
  const block: Rect = { x: 100, y: 100, width: 100, height: 100 };

  it("keeps a free position", () => {
    expect(freeSpot({ x: 300, y: 100 }, size, [block], { x: 0, y: 0 })).toEqual({ x: 300, y: 100 });
  });

  it("moves to the nearest side of what is in the way, keeping the gap", () => {
    // Above is nearest.
    expect(freeSpot({ x: 110, y: 100 }, size, [block], { x: 0, y: 0 })).toEqual({ x: 110, y: 100 - 40 - GAP });
    // Above is out of bounds, so the right side is used.
    expect(freeSpot({ x: 110, y: 100 }, size, [block], { x: 0, y: 50 })).toEqual({ x: 200 + GAP, y: 100 });
  });

  it("falls back below everything", () => {
    const wall: Rect = { x: 0, y: 0, width: 10_000, height: 500 };
    expect(freeSpot({ x: 40, y: 40 }, size, [wall], { x: 0, y: 0 })).toEqual({ x: 40, y: 500 + GAP });
  });
});

describe("route", () => {
  const a: Rect = { x: 0, y: 0, width: 100, height: 40 };

  it("runs straight down between boxes that share a column", () => {
    expect(route(a, { x: 50, y: 100, width: 100, height: 40 })).toEqual([
      { x: 75, y: 40 },
      { x: 75, y: 100 },
    ]);
  });

  it("jogs between boxes in different columns", () => {
    expect(route(a, { x: 200, y: 100, width: 100, height: 40 })).toEqual([
      { x: 50, y: 40 },
      { x: 50, y: 70 },
      { x: 250, y: 70 },
      { x: 250, y: 100 },
    ]);
  });

  it("runs sideways between boxes in the same row", () => {
    expect(route(a, { x: 200, y: 10, width: 100, height: 40 })).toEqual([
      { x: 100, y: 25 },
      { x: 200, y: 25 },
    ]);
    expect(route({ x: 300, y: 0, width: 50, height: 40 }, a)).toEqual([
      { x: 300, y: 20 },
      { x: 100, y: 20 },
    ]);
  });
});

describe("applyArrangement on random positions", () => {
  it("always keeps the layout valid", async () => {
    const groups = [group("root", { kind: "package" })];
    const nodes = [];
    const edges = [];
    for (let g = 0; g < 4; g += 1) {
      const outer = `dir:${g}`;
      groups.push(group(outer, { kind: "package", parent: "root" }));
      for (let m = 0; m < 2; m += 1) {
        const module = `module:${g}/${m}.py#`;
        groups.push(group(module, { parent: outer, module: `${g}/${m}.py#` }));
        for (let c = 0; c < 3; c += 1) {
          const id = `${g}/${m}.py#class:C${c}`;
          nodes.push(node(id, { group: module }));
          if (c > 0) edges.push(edge(id, `${g}/${m}.py#class:C${c - 1}`));
        }
      }
      if (g > 0) edges.push(edge(`${g}/0.py#class:C0`, `${g - 1}/1.py#class:C2`, { kind: "generalization" }));
    }
    nodes.push(node("main.py#class:App", { group: "missing" }));
    edges.push(edge("main.py#class:App", "0/0.py#class:C0"));
    const big = diagram({ groups, nodes, edges });
    const bigGraph = visibleGraph(big, DEFAULT_FILTERS, new Set());
    const bigBase = await layoutDiagram(bigGraph, measure);
    expect(bigBase.problems).toEqual([]);

    let seed = 7;
    const random = () => {
      seed = (seed * 1103515245 + 12345) % 2147483648;
      return seed / 2147483648;
    };
    const frames = new Map(bigBase.groups.map((g) => [g.group.id, g]));
    for (let round = 0; round < 40; round += 1) {
      const positions: Record<string, { frame: string | null; dx: number; dy: number }> = {};
      for (const placed of bigBase.nodes) {
        if (placed.visual.type !== "symbol" || random() < 0.6) continue;
        const own = placed.visual.group;
        const box = own ? frames.get(own) : undefined;
        positions[placed.visual.id] = {
          frame: own,
          dx: Math.round(random() * ((box?.width ?? bigBase.width) + 300)),
          dy: Math.round(random() * ((box?.height ?? bigBase.height) + 300)),
        };
      }
      const result = applyArrangement(bigBase, positions, bigGraph);
      expect(result.rejected).toEqual([]);
      expect(result.layout.problems).toEqual([]);
      expect(orthogonal(result.layout)).toBe(true);
      expect(result.placed.size).toBe(Object.keys(positions).length);
    }
  });
});
