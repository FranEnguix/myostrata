import { beforeAll, describe, expect, it } from "vitest";

import { heatOf } from "../architecture/heat";
import { layoutDiagram, type DiagramLayout } from "../architecture/layout";
import type { TextMeasure } from "../architecture/measure";
import { DEFAULT_FILTERS, visibleGraph } from "../architecture/model";
import { diagram, edge, group, member, node } from "../architecture/testDiagram";
import { drawExport, escapeText, type ExportDrawing } from "./draw";
import { PALETTES } from "./palette";

const measure: TextMeasure = (text) => text.length * 7;

const model = diagram({
  groups: [group("module:a.py#", { module: "a.py#", label: "a.py" }), group("module:b.py#", { module: "b.py#" })],
  nodes: [
    node("a.py#", { kind: "module", group: "module:a.py#" }),
    node("a.py#fn:make", { kind: "function", parent: "a.py#", group: "module:a.py#", status: "added" }),
    node("a.py#class:User", {
      name: "User<T & U>",
      group: "module:a.py#",
      status: "modified",
      lines: { added: 3, removed: 1 },
      members: [member("field:name", { status: "added" })],
      membersChanged: 1,
    }),
    node("b.py#class:Admin", { group: "module:b.py#", status: "deleted" }),
    node("b.py#class:Audit", { group: "module:b.py#" }),
  ],
  edges: [
    edge("b.py#class:Admin", "a.py#class:User", { kind: "generalization", status: "added" }),
    edge("a.py#fn:make", "a.py#class:User"),
    edge("b.py#class:Audit", "b.py#class:Admin", { kind: "composition", label: "parts" }),
  ],
});

let layout: DiagramLayout;
beforeAll(async () => {
  layout = await layoutDiagram(visibleGraph(model, DEFAULT_FILTERS, new Set()), measure);
});

function draw(patch: Partial<ExportDrawing> = {}) {
  return drawExport({
    layout,
    area: null,
    palette: PALETTES.light,
    measure,
    heat: null,
    reduceDimming: false,
    legend: true,
    scope: ["Current diagram, combined view"],
    metadata: [],
    warnings: [],
    transparent: false,
    title: "Architecture diagram",
    ...patch,
  });
}

function parse(svg: string): Document {
  const document = new DOMParser().parseFromString(svg, "image/svg+xml");
  expect(document.getElementsByTagName("parsererror")).toHaveLength(0);
  return document;
}

// The backend's allowlist (src-tauri/src/export/svg.rs); both must accept every drawing.
const ELEMENTS = new Set([
  "svg",
  "g",
  "defs",
  "title",
  "desc",
  "marker",
  "pattern",
  "clipPath",
  "rect",
  "path",
  "line",
  "polyline",
  "polygon",
  "circle",
  "ellipse",
  "text",
  "tspan",
]);
const ATTRIBUTES = new Set(
  (
    "id version viewBox preserveAspectRatio width height x y dx dy transform x1 y1 x2 y2 rx ry cx cy r d points " +
    "fill fill-opacity fill-rule stroke stroke-width stroke-opacity stroke-dasharray stroke-linejoin stroke-linecap " +
    "opacity clip-path clipPathUnits marker-start marker-end markerWidth markerHeight markerUnits refX refY orient " +
    "patternUnits patternTransform font-family font-size font-weight font-style text-anchor text-decoration " +
    "dominant-baseline xml:space xmlns"
  ).split(" "),
);

describe("drawExport", () => {
  it("draws a self-contained, static SVG the backend accepts", () => {
    const { svg, width, height } = draw();
    const document = parse(svg);
    const root = document.documentElement;
    expect(root.getAttribute("viewBox")).toBe(`0 0 ${width} ${height}`);
    expect(width).toBeGreaterThanOrEqual(layout.width);
    const ids = new Set([...document.querySelectorAll("[id]")].map((e) => e.id));
    for (const element of document.getElementsByTagName("*")) {
      expect(ELEMENTS.has(element.localName), element.localName).toBe(true);
      for (const attribute of element.attributes) {
        expect(ATTRIBUTES.has(attribute.name), attribute.name).toBe(true);
        const reference = /^url\(#([A-Za-z0-9_-]+)\)$/.exec(attribute.value);
        if (attribute.value.includes("url(")) expect(reference && ids.has(reference[1] ?? "")).toBe(true);
      }
    }
    expect(svg).not.toMatch(/class=|style=|href|<script|on[a-z]+=/i);
    expect(svg).toContain("'IBM Plex Sans', sans-serif");
  });

  it("escapes names and replaces characters XML cannot hold", () => {
    const { svg } = draw();
    expect(svg).toContain("User&lt;T &amp; U&gt;");
    expect(escapeText("a\u0000b\uD800c")).toBe("a�b�c");
    parse(draw({ title: "bad \u0001 title" }).svg);
  });

  it("draws status outlines, markers for every relationship drawn, and a matching legend", () => {
    const { svg } = draw();
    expect(svg).toContain('id="m-generalization-added"');
    expect(svg).toContain('id="m-composition-unchanged"');
    expect(svg).toContain('marker-start="url(#m-composition-unchanged)"');
    expect(svg).toContain(`stroke="${PALETTES.light.deleted}" stroke-width="1.5" stroke-dasharray="6 4"`);
    for (const label of ["Legend", "Deleted", "Modified", "Generalization", "Composition", "Added relationship"]) {
      expect(svg).toContain(`>${label}</text>`);
    }
    // Only states some box has: the added function is a row of its module.
    expect(svg).not.toContain(">Added</text>");
    expect(svg).toContain(">Current diagram, combined view</text>");
    const without = draw({ legend: false }).svg;
    expect(without).not.toContain(">Legend</text>");
    expect(without).not.toContain(">Current diagram, combined view</text>");
  });

  it("keeps warnings without legend or metadata, and names the repository only on request", () => {
    const { svg } = draw({ legend: false, warnings: ["2 source files could not be fully analyzed."] });
    expect(svg).toContain("Warning: 2 source files could not be fully analyzed.");
    expect(svg).not.toContain("Repository:");
    expect(draw({ metadata: ["Repository: secret-project"] }).svg).toContain("Repository: secret-project");
  });

  it("clips a visible area and leaves out what lies outside it", () => {
    const first = layout.nodes[0];
    if (!first) throw new Error("no nodes");
    const area = { x: first.x - 1, y: first.y - 1, width: first.width + 2, height: first.height + 2 };
    const { svg, width } = draw({ area, legend: false });
    expect(svg).toContain('<clipPath id="area">');
    expect(svg).toContain('clip-path="url(#area)"');
    expect(width).toBe(Math.ceil(area.width + 32));
    const outside = layout.nodes.filter(
      (n) => n.x > area.x + area.width || n.y > area.y + area.height || n.x + n.width < area.x,
    );
    expect(outside.length).toBeGreaterThan(0);
    const full = draw({ legend: false }).svg;
    expect((svg.match(/<g opacity/g) ?? []).length).toBeLessThanOrEqual((full.match(/<g opacity/g) ?? []).length);
    expect(svg.length).toBeLessThan(full.length);
  });

  it("draws an opaque or transparent background and the chosen theme", () => {
    const light = draw().svg;
    expect(light).toContain(`<rect width="`);
    expect(light).toContain(`fill="${PALETTES.light.page}"`);
    const dark = draw({ palette: PALETTES.dark }).svg;
    expect(dark).toContain(`fill="${PALETTES.dark.nodeBody}"`);
    const clear = draw({ transparent: true }).svg;
    expect(clear).not.toContain(`fill="${PALETTES.light.page}"`);
  });

  it("tints heated boxes and adds the heat scale to the legend", () => {
    const graph = visibleGraph(model, DEFAULT_FILTERS, new Set());
    const heat = heatOf(graph.nodes, graph.edges, "changedLines");
    const { svg } = draw({ heat });
    expect(svg).toContain(`fill="${PALETTES.light.heat}"`);
    expect(svg).toContain("Heat map: Changed lines");
  });
});
