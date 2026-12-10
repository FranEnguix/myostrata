/**
 * Layout timings for docs/PERFORMANCE.md, apart from parsing and comparison.
 * Skipped in the ordinary test run; `npm run bench:layout` runs it.
 */
import { appendFileSync, mkdirSync } from "node:fs";
import { describe, it } from "vitest";

import { layoutDiagram } from "./layout";
import type { TextMeasure } from "./measure";
import { DEFAULT_FILTERS, initialCollapsed, visibleGraph } from "./model";
import { diagram, edge, group, member, node } from "./testDiagram";

const RUNS = Number(process.env.BENCH_RUNS ?? 5);
/** Results are appended here: the test runner keeps console output of passing tests to itself. */
const OUT = "target/bench-layout.md";

function report(line: string) {
  mkdirSync("target", { recursive: true });
  appendFileSync(OUT, `${line}\n`);
}
// Close to the diagram font's average advance at its size.
const measure: TextMeasure = (text) => text.length * 7;

/** `count` classes, ten to a module and ten modules to a package, each extending the previous one and using another. */
function generated(count: number) {
  const modules = Math.ceil(count / 10);
  const packages = Math.ceil(modules / 10);
  const groups = [
    ...Array.from({ length: packages }, (_, p) => group(`package:p${p}`, { kind: "package", label: `p${p}` })),
    ...Array.from({ length: modules }, (_, m) =>
      group(`module:p${Math.floor(m / 10)}/m${m}.py#`, { parent: `package:p${Math.floor(m / 10)}`, label: `m${m}.py` }),
    ),
  ];
  const id = (i: number) => `p${Math.floor(i / 100)}/m${Math.floor(i / 10)}.py#class:C${i}`;
  const nodes = Array.from({ length: count }, (_, i) =>
    node(id(i), {
      group: `module:p${Math.floor(i / 100)}/m${Math.floor(i / 10)}.py#`,
      status: i % 7 === 0 ? "modified" : "unchanged",
      members: [member("field:value"), member("method:run", { kind: "method" })],
    }),
  );
  const edges = nodes.flatMap((_, i) => [
    ...(i % 10 > 0 ? [edge(id(i), id(i - 1), { kind: "generalization" })] : []),
    ...(i >= 10 ? [edge(id(i), id((i * 7) % i))] : []),
  ]);
  return diagram({ groups, nodes, edges });
}

function stats(times: number[]): string {
  const sorted = [...times].sort((a, b) => a - b);
  const median = sorted[Math.floor(sorted.length / 2)] ?? 0;
  const max = sorted.at(-1) ?? 0;
  return `median ${median.toFixed(0)} ms, max ${max.toFixed(0)} ms`;
}

describe.skipIf(import.meta.env.MODE !== "bench")("layout timings", () => {
  for (const count of [250, 1000, 3000]) {
    it(`lays out ${count} expanded classes`, async () => {
      const model = generated(count);
      const graph = visibleGraph(model, DEFAULT_FILTERS, new Set());
      const times: number[] = [];
      for (let run = 0; run < RUNS; run += 1) {
        const started = performance.now();
        await layoutDiagram(graph, measure);
        times.push(performance.now() - started);
      }
      report(
        `| ${count} classes, all groups open | ${graph.nodes.length} boxes, ${graph.edges.length} relationships | ${stats(times)} |`,
      );
    }, 600_000);
  }

  it("opens 10,000 classes collapsed to the visible budget", async () => {
    const model = generated(10_000);
    const times: number[] = [];
    let boxes = 0;
    for (let run = 0; run < RUNS; run += 1) {
      const started = performance.now();
      const collapsed = initialCollapsed(model, DEFAULT_FILTERS);
      const grouped = performance.now();
      const graph = visibleGraph(model, DEFAULT_FILTERS, collapsed);
      const visible = performance.now();
      await layoutDiagram(graph, measure);
      const done = performance.now();
      report(
        `stages: grouping ${(grouped - started).toFixed(0)} ms, visible graph ${(visible - grouped).toFixed(0)} ms, layout ${(done - visible).toFixed(0)} ms (${graph.nodes.length} boxes, ${graph.edges.length} relationships)`,
      );
      times.push(done - started);
      boxes = graph.nodes.length;
    }
    report(`| 10,000 classes, initial grouping | ${boxes} boxes | ${stats(times)} |`);
  }, 3_600_000);
});
