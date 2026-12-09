import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import { ipc } from "../../services/ipc";
import type { ExportPlan } from "../../types/generated/ExportPlan";
import { layoutDiagram, type DiagramLayout } from "../architecture/layout";
import type { TextMeasure } from "../architecture/measure";
import { DEFAULT_FILTERS, visibleGraph } from "../architecture/model";
import { diagram, group, node } from "../architecture/testDiagram";
import { ExportDialog, planNotes, type ExportSource } from "./ExportDialog";

// Progress events are delivered by `emit` below.
const listeners = new Map<string, (event: { payload: unknown }) => void>();
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((name: string, handler: (event: { payload: unknown }) => void) => {
    listeners.set(name, handler);
    return Promise.resolve(() => {
      if (listeners.get(name) === handler) listeners.delete(name);
    });
  }),
}));
function emit(name: string, payload: unknown) {
  act(() => listeners.get(name)?.({ payload }));
}
vi.mock("../../services/ipc", () => ({
  ipc: { planExport: vi.fn(), previewExport: vi.fn(), saveExport: vi.fn(), cancelExport: vi.fn() },
  events: { exportProgress: "export-progress" },
  toAppError: (error: unknown) => error,
}));

const planExport = vi.mocked(ipc.planExport);
const previewExport = vi.mocked(ipc.previewExport);
const saveExport = vi.mocked(ipc.saveExport);
const cancelExport = vi.mocked(ipc.cancelExport);

const measure: TextMeasure = (text) => text.length * 7;
const model = diagram({
  groups: [group("module:a.py#", { module: "a.py#", label: "a.py" })],
  nodes: [
    node("a.py#class:User", { group: "module:a.py#", status: "added" }),
    node("a.py#class:Admin", { group: "module:a.py#" }),
  ],
});

let layout: DiagramLayout;
beforeAll(async () => {
  layout = await layoutDiagram(visibleGraph(model, DEFAULT_FILTERS, new Set()), measure);
});

function source(patch: Partial<ExportSource> = {}): ExportSource {
  return {
    diagram: model,
    layout,
    visible: null,
    heat: null,
    heatMetric: null,
    reduceDimming: false,
    view: { filters: DEFAULT_FILTERS, focusName: null },
    revisions: {
      repository: "secret-repo",
      base: { endpoint: { kind: "head" }, title: "main", commit: "abcdef1234", unborn: false, capturedAtMs: 0 },
      target: {
        endpoint: { kind: "workingTree" },
        title: "Working tree",
        commit: null,
        unborn: false,
        capturedAtMs: 0,
      },
    },
    stale: false,
    measure,
    ...patch,
  };
}

function plan(patch: Partial<ExportPlan> = {}): ExportPlan {
  return {
    width: 640,
    height: 480,
    svgBytes: 2048,
    elements: 40,
    png: { width: 1280, height: 960, pixels: 1_228_800, fits: true },
    pdf: {
      pages: 1,
      columns: 1,
      rows: 1,
      landscape: true,
      scale: 0.5,
      smallestText: 6.5,
      smallText: false,
      fits: true,
    },
    fallbackCharacters: 0,
    missingCharacters: 0,
    ...patch,
  };
}

const exportButton = () => screen.getByRole("button", { name: /^Export/ });
const lastSvg = () => planExport.mock.calls.at(-1)?.[0] ?? "";

beforeEach(() => {
  document.documentElement.dataset.theme = "light";
  listeners.clear();
  planExport.mockReset().mockResolvedValue(plan());
  previewExport.mockReset().mockResolvedValue(new ArrayBuffer(8));
  saveExport.mockReset();
  cancelExport.mockReset().mockResolvedValue(null);
  URL.createObjectURL = vi.fn(() => "blob:preview");
  URL.revokeObjectURL = vi.fn();
});
afterEach(() => vi.useRealTimers());

describe("ExportDialog", () => {
  it("plans an SVG with the legend and without metadata by default", async () => {
    render(<ExportDialog source={source()} onClose={() => undefined} />);
    await waitFor(() => expect(planExport).toHaveBeenCalled());
    expect(planExport.mock.calls.at(-1)?.[1]).toMatchObject({ format: "svg" });
    expect(lastSvg()).toContain(">Legend</text>");
    expect(lastSvg()).not.toContain("secret-repo");
    expect(screen.getByRole("checkbox", { name: "Legend" })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: /Repository name/ })).not.toBeChecked();
    await screen.findByText("640 × 480 pixels at natural size");
    expect(await screen.findByAltText("Preview of the exported diagram")).toHaveAttribute("src", "blob:preview");
    expect(exportButton()).toBeEnabled();
  });

  it("adds the repository and revisions only when asked", async () => {
    render(<ExportDialog source={source()} onClose={() => undefined} />);
    fireEvent.click(screen.getByRole("checkbox", { name: /Repository name/ }));
    await waitFor(() => expect(lastSvg()).toContain("secret-repo"));
    expect(lastSvg()).toContain("main abcdef1");
  });

  it("refuses a PNG over the size limit", async () => {
    planExport.mockResolvedValue(plan({ png: { width: 20_000, height: 960, pixels: 19_200_000, fits: false } }));
    render(<ExportDialog source={source()} onClose={() => undefined} />);
    fireEvent.change(screen.getByLabelText("Format"), { target: { value: "png" } });
    expect(await screen.findByRole("alert")).toHaveTextContent(/over the size limit/);
    expect(planExport.mock.calls.at(-1)?.[1]).toMatchObject({ format: "png", pngScale: 2 });
    expect(exportButton()).toBeDisabled();
  });

  it("keeps the PDF background and describes the pages", async () => {
    render(<ExportDialog source={source()} onClose={() => undefined} />);
    fireEvent.change(screen.getByLabelText("Background"), { target: { value: "transparent" } });
    fireEvent.change(screen.getByLabelText("Format"), { target: { value: "pdf" } });
    expect(screen.getByLabelText("Background")).toBeDisabled();
    expect(screen.getByLabelText("Background")).toHaveValue("opaque");
    await screen.findByText("1 page, A4 landscape, 50% of natural size");
    expect(planExport.mock.calls.at(-1)?.[1]).toMatchObject({ format: "pdf", pagination: "fit", paper: "a4" });
  });

  it("saves, shows progress, and reports the file", async () => {
    let finish: (value: Awaited<ReturnType<typeof ipc.saveExport>>) => void = () => undefined;
    saveExport.mockReturnValue(new Promise((resolve) => (finish = resolve)));
    render(<ExportDialog source={source()} onClose={() => undefined} />);
    await waitFor(() => expect(exportButton()).toBeEnabled());
    fireEvent.click(exportButton());
    expect(saveExport).toHaveBeenCalledWith(lastSvg(), expect.objectContaining({ format: "svg" }), "architecture");
    emit("export-progress", { done: 1, total: 3 });
    expect(screen.getByText("Page 1 of 3")).toBeInTheDocument();
    act(() => finish({ type: "saved", fileName: "architecture.svg", bytes: 2048, textAsShapes: false }));
    expect(await screen.findByText(/^Saved architecture\.svg/)).toBeInTheDocument();
    expect(screen.queryByText("Page 1 of 3")).not.toBeInTheDocument();
  });

  it("cancels a running export when closed", async () => {
    saveExport.mockReturnValue(new Promise(() => undefined));
    const onClose = vi.fn();
    render(<ExportDialog source={source()} onClose={onClose} />);
    await waitFor(() => expect(exportButton()).toBeEnabled());
    fireEvent.click(exportButton());
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(cancelExport).toHaveBeenCalled();
    expect(onClose).toHaveBeenCalled();
  });

  it("says when the diagram is being updated", () => {
    render(<ExportDialog source={source({ stale: true })} onClose={() => undefined} />);
    expect(screen.getByText(/being updated/)).toBeInTheDocument();
  });
});

describe("planNotes", () => {
  it("warns about small text, fonts and too many pages", () => {
    const notes = planNotes(
      plan({
        pdf: {
          pages: 240,
          columns: 20,
          rows: 12,
          landscape: false,
          scale: 0.75,
          smallestText: 4,
          smallText: true,
          fits: false,
        },
        fallbackCharacters: 1,
        missingCharacters: 2,
      }),
      "pdf",
      "letter",
    );
    expect(notes.facts).toContain("240 pages (20 across, 12 down), Letter portrait, full size");
    expect(notes.warnings).toHaveLength(3);
    expect(notes.errors).toEqual([expect.stringContaining("240 pages")]);
    expect(planNotes(plan({ missingCharacters: 2 }), "svg", "a4").warnings).toEqual([]);
  });
});
