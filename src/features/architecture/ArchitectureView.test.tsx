import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { useMainStore } from "../../app/store";
import { ipc } from "../../services/ipc";
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import type { ComparisonDto } from "../../types/generated/ComparisonDto";
import type { RepositorySummary } from "../../types/generated/RepositorySummary";
import type { RefSnapshot } from "../../types/generated/RefSnapshot";
import type { Settings } from "../../types/generated/Settings";
import { ArchitectureDetails } from "./ArchitectureDetails";
import { ArchitectureView } from "./ArchitectureView";
import { useCommitChanges } from "../git-history/commitChanges";
import { useArrangementStore } from "./arrangementStore";
import { DEFAULT_FILTERS } from "./model";
import { useArchitectureStore } from "./store";
import { diagram, edge, external, group, member, node } from "./testDiagram";

vi.mock("../../services/ipc", () => ({
  ipc: {
    getArchitecture: vi.fn(),
    openFileComparison: vi.fn(),
    openSymbolComparison: vi.fn(),
    getArrangement: vi.fn(),
    saveArrangement: vi.fn(),
  },
  events: { architectureProgress: "architecture-progress" },
  toAppError: (error: unknown) => error,
}));

const getArchitecture = vi.mocked(ipc.getArchitecture);
const openSymbolComparison = vi.mocked(ipc.openSymbolComparison);
const getArrangement = vi.mocked(ipc.getArrangement);
const saveArrangement = vi.mocked(ipc.saveArrangement);

const model = diagram({
  groups: [group("module:a.py#", { module: "a.py#" }), group("module:b.py#", { module: "b.py#" })],
  nodes: [
    node("a.py#class:User", {
      group: "module:a.py#",
      path: "a.py",
      status: "modified",
      members: [member("field:name"), member("method:rename", { kind: "method", status: "added" })],
    }),
    node("b.py#class:Admin", { group: "module:b.py#", path: "b.py", status: "added" }),
    node("b.py#class:Audit", { group: "module:b.py#", path: "b.py" }),
  ],
  edges: [
    edge("b.py#class:Admin", "a.py#class:User", { kind: "generalization", status: "added" }),
    edge("b.py#class:Audit", "b.py#class:Admin", { kind: "association" }),
  ],
});

function openComparison(comparisonId = 7) {
  useMainStore.setState({
    session: {
      id: "session-1",
      repository: { displayName: "repo" } as RepositorySummary,
      refs: {} as RefSnapshot,
    },
    comparison: { status: "ready", result: { comparisonId, files: [] } as unknown as ComparisonDto },
  });
}

function box(name: RegExp) {
  return screen.getByRole("button", { name });
}

async function renderReady(response: ArchitectureDiagram = model) {
  getArchitecture.mockResolvedValue(response);
  openComparison();
  render(<ArchitectureView />);
  const canvas = screen.getByRole("group", { name: "Architecture diagram" });
  await waitFor(() => expect(canvas).toHaveAttribute("data-layout", "ok"));
  return canvas;
}

beforeEach(() => {
  useMainStore.setState({ settings: null });
  getArchitecture.mockReset();
  getArrangement.mockReset();
  getArrangement.mockResolvedValue({});
  saveArrangement.mockReset();
  saveArrangement.mockResolvedValue(null);
  useArrangementStore.setState({ sessionId: null, positions: {}, moving: false, undo: null, error: null });
  useArchitectureStore.getState().reset();
  useArchitectureStore.setState({ filters: DEFAULT_FILTERS, presentation: "diagram" });
  useCommitChanges.getState().reset();
});

describe("ArchitectureView", () => {
  it("requests the comparison's diagram and draws every component with a valid layout", async () => {
    await renderReady();
    expect(getArchitecture).toHaveBeenCalledWith("session-1", 7, "combined");
    expect(box(/^User, Modified/)).toBeInTheDocument();
    expect(box(/^Admin, Added/)).toBeInTheDocument();
    expect(box(/^Audit, Unchanged/)).toBeInTheDocument();
    expect(screen.getByText("3 components")).toBeInTheDocument();
  });

  it("pins on click, fades unrelated components and clears with Escape", async () => {
    const canvas = await renderReady();
    fireEvent.click(box(/^User/));
    expect(useArchitectureStore.getState().pinned).toBe("a.py#class:User");
    expect(box(/^User/)).toHaveAttribute("aria-pressed", "true");
    expect(box(/^Audit/)).toHaveClass("faded");
    expect(box(/^Admin/)).not.toHaveClass("faded");

    fireEvent.keyDown(canvas, { key: "Escape" });
    expect(useArchitectureStore.getState().pinned).toBeNull();
    expect(box(/^Audit/)).not.toHaveClass("faded");
  });

  it("highlights a hovered history commit's changes without replacing a pin", async () => {
    await renderReady();
    const commit = "c".repeat(40);
    useCommitChanges.setState({
      sessionId: "session-1",
      hovered: commit,
      entries: new Map([
        [
          commit,
          {
            status: "ready",
            changes: {
              commit,
              parent: null,
              components: [
                { id: "b.py#class:Admin", target: "b.py#class:Admin", name: "Admin", qualifiedName: "Admin", kind: "class", path: "b.py", status: "added" },
                { id: "c.py#class:Gone", target: "c.py#class:Gone", name: "Gone", qualifiedName: "Gone", kind: "class", path: "c.py", status: "added" },
              ],
              total: 2,
              added: 2,
              deleted: 0,
              modified: 0,
              unknown: 0,
              limited: false,
            },
          },
        ],
      ]),
    });
    expect(await screen.findByText(/Highlighting the 1 component of this diagram that ccccccc changed; 1 not in this diagram/)).toBeInTheDocument();
    expect(box(/^Admin/)).not.toHaveClass("faded");
    expect(box(/^User/)).toHaveClass("faded");
    expect(useMainStore.getState().selection).toBeNull();

    // A pin keeps its own highlight; the commit is only described.
    fireEvent.click(box(/^Audit/));
    expect(box(/^User/)).toHaveClass("faded");
    expect(box(/^Audit/)).not.toHaveClass("faded");
    expect(screen.getByText(/Clear the pin or focus to highlight them/)).toBeInTheDocument();

    act(() => useCommitChanges.getState().hover(null));
    expect(screen.queryByText(/ccccccc/)).toBeNull();
  });

  it("clears the pin on a background click", async () => {
    await renderReady();
    fireEvent.click(box(/^Admin/));
    expect(useArchitectureStore.getState().pinned).toBe("b.py#class:Admin");
    const background = document.querySelector(".diagram-background");
    expect(background).not.toBeNull();
    fireEvent.click(background as Element);
    expect(useArchitectureStore.getState().pinned).toBeNull();
  });

  it("shows a tooltip for the hovered component without pinning it", async () => {
    await renderReady();
    fireEvent.pointerOver(box(/^Admin/), { clientX: 10, clientY: 10 });
    expect(screen.getByRole("tooltip")).toHaveTextContent("Admin");
    expect(box(/^User/)).not.toHaveClass("faded");
    expect(useArchitectureStore.getState().pinned).toBeNull();
  });

  it("asks for the base perspective in Base only, and filters locally in Changed only", async () => {
    await renderReady();
    getArchitecture.mockResolvedValue({ ...model, perspective: "base" });
    fireEvent.click(screen.getByRole("radio", { name: "Base only" }));
    await waitFor(() => expect(getArchitecture).toHaveBeenLastCalledWith("session-1", 7, "base"));

    getArchitecture.mockClear();
    fireEvent.click(screen.getByRole("radio", { name: "Changed only" }));
    await waitFor(() => expect(getArchitecture).toHaveBeenCalledWith("session-1", 7, "combined"));
    await waitFor(() => expect(screen.queryByRole("button", { name: /^Audit/ })).toBeNull());
    expect(box(/^User/)).toBeInTheDocument();
  });

  it("explains an empty comparison instead of drawing", async () => {
    getArchitecture.mockResolvedValue(
      diagram({
        nodes: [],
        baseCoverage: { files: 0, complete: 0, partial: 0, notAnalyzed: 0, diagnostics: 0 },
        targetCoverage: { files: 0, complete: 0, partial: 0, notAnalyzed: 0, diagnostics: 0 },
      }),
    );
    openComparison();
    render(<ArchitectureView />);
    expect(await screen.findByText(/Neither snapshot contains/)).toBeInTheDocument();
    expect(screen.getByRole("group", { name: "Architecture diagram" })).toHaveAttribute("data-layout", "empty");
  });

  it("shows the backend's error with a retry", async () => {
    getArchitecture.mockRejectedValueOnce({ code: "INTERNAL", message: "Analysis failed." });
    openComparison();
    render(<ArchitectureView />);
    expect(await screen.findByText("Analysis failed.")).toBeInTheDocument();
    getArchitecture.mockResolvedValue(model);
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(getArchitecture).toHaveBeenCalledTimes(2));
  });
});

describe("search", () => {
  it("reveals a hidden result, pins it and says which filter changed", async () => {
    await renderReady();
    fireEvent.click(screen.getByRole("radio", { name: "Changed only" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: /^Audit/ })).toBeNull());

    const search = screen.getByRole("combobox", { name: "Search components" });
    fireEvent.change(search, { target: { value: "aud" } });
    expect(screen.getByRole("option", { name: /Audit/ })).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(search, { key: "Enter" });

    expect(useArchitectureStore.getState().pinned).toBe("b.py#class:Audit");
    expect(useArchitectureStore.getState().filters.view).toBe("combined");
    expect(screen.getByText("To show the result: Switched to Combined.")).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: /^Audit/ })).toHaveAttribute("aria-pressed", "true");
  });

  it("marks a member found by search in its pinned box", async () => {
    await renderReady();
    const search = screen.getByRole("combobox", { name: "Search components" });
    fireEvent.change(search, { target: { value: "rename" } });
    fireEvent.mouseDown(screen.getByRole("option", { name: /User\.rename/ }));
    expect(useArchitectureStore.getState().pinned).toBe("a.py#class:User");
    await waitFor(() =>
      expect(document.querySelector('[data-target="row"][data-id="method:rename"]')).toHaveClass("pinned"),
    );
  });

  it("goes to a collapsed group by expanding it", async () => {
    await renderReady();
    act(() => useArchitectureStore.getState().setCollapsed(new Set(["module:b.py#"])));
    await waitFor(() => expect(screen.queryByRole("button", { name: /^Audit/ })).toBeNull());
    fireEvent.change(screen.getByRole("combobox", { name: "Go to a group and fit the view to it" }), {
      target: { value: "module:b.py#" },
    });
    expect(useArchitectureStore.getState().collapsed?.has("module:b.py#")).toBe(false);
    expect(await screen.findByRole("button", { name: /^Audit/ })).toBeInTheDocument();
  });
});

describe("scope filters", () => {
  it("shows one group's declarations, or those whose path matches, and counts the rest as hidden", async () => {
    await renderReady();
    fireEvent.change(screen.getByRole("combobox", { name: "Group" }), { target: { value: "module:b.py#" } });
    await waitFor(() => expect(screen.queryByRole("button", { name: /^User/ })).toBeNull());
    expect(box(/^Admin/)).toBeInTheDocument();
    expect(screen.getByText(/2 components · 1 hidden/)).toBeInTheDocument();

    fireEvent.change(screen.getByRole("combobox", { name: "Group" }), { target: { value: "" } });
    const path = screen.getByRole("searchbox", { name: "Path contains" });
    fireEvent.change(path, { target: { value: "a.py" } });
    // Typing alone does not filter; Enter applies.
    expect(useArchitectureStore.getState().filters.path).toBe("");
    fireEvent.keyDown(path, { key: "Enter" });
    expect(useArchitectureStore.getState().filters.path).toBe("a.py");
    await waitFor(() => expect(screen.queryByRole("button", { name: /^Admin/ })).toBeNull());
    expect(box(/^User/)).toBeInTheDocument();
  });
});

describe("dependency focus and heat map", () => {
  it("shows only the neighborhood, and Escape clears the pin before the focus", async () => {
    const canvas = await renderReady();
    act(() => useArchitectureStore.getState().setFocus({ nodeId: "a.py#class:User", direction: "incoming", depth: 1 }));
    expect(await screen.findByText(/Dependencies of User \(incoming, depth 1\): 2 components/)).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByRole("button", { name: /^Audit/ })).toBeNull());
    expect(box(/^Admin/)).toBeInTheDocument();

    fireEvent.keyDown(canvas, { key: "Escape" });
    expect(useArchitectureStore.getState().pinned).toBeNull();
    expect(useArchitectureStore.getState().focus).not.toBeNull();
    fireEvent.keyDown(canvas, { key: "Escape" });
    expect(useArchitectureStore.getState().focus).toBeNull();
    expect(await screen.findByRole("button", { name: /^Audit/ })).toBeInTheDocument();
  });

  it("tints changed declarations and explains the scale when the heat map is on", async () => {
    const updateSettings = vi.fn(() => Promise.resolve());
    useMainStore.setState({
      settings: { heatMapEnabled: false, heatMetric: "changedLines", showExternalPlaceholders: true } as Settings,
      updateSettings,
    });
    const withLines = {
      ...model,
      nodes: model.nodes.map((n) => (n.status === "modified" ? { ...n, lines: { added: 4, removed: 1 } } : n)),
    };
    await renderReady(withLines);
    fireEvent.click(screen.getByRole("button", { name: "Heat map" }));
    expect(updateSettings).toHaveBeenCalledWith({ heatMapEnabled: true });

    act(() => useMainStore.setState({ settings: { ...useMainStore.getState().settings, heatMapEnabled: true } as Settings }));
    expect(screen.getByRole("note", { name: "Heat map: Changed lines" })).toHaveTextContent("5");
    expect(box(/^User/).querySelector(".heat")).not.toBeNull();
    expect(box(/^Audit/)).toHaveClass("heat-faded");
    // Added declarations keep their state cues and stay off the scale.
    expect(box(/^Admin/).querySelector(".heat")).toBeNull();
    expect(box(/^Admin/)).not.toHaveClass("heat-faded");
  });
});

describe("accessible alternatives", () => {
  it("switches to the outline, keeping the diagram out of reach, and back", async () => {
    const canvas = await renderReady();
    fireEvent.click(screen.getByRole("radio", { name: "Outline" }));
    expect(screen.getByRole("tree", { name: "Architecture outline" })).toBeInTheDocument();
    expect(canvas).toHaveAttribute("aria-hidden", "true");
    expect(canvas).toHaveAttribute("inert");
    fireEvent.click(screen.getByRole("radio", { name: "Diagram" }));
    expect(screen.queryByRole("tree")).toBeNull();
    expect(canvas).not.toHaveAttribute("inert");
  });

  it("fades less with Reduce dimming", async () => {
    useMainStore.setState({ settings: { reduceDimming: true, showExternalPlaceholders: true } as Settings });
    const canvas = await renderReady();
    expect(canvas).toHaveClass("reduce-dimming");
  });
});

describe("source comparison", () => {
  // Declarations with their A and B identifiers, and an external dependency.
  const traced = diagram({
    ...model,
    nodes: model.nodes.map((n) => ({ ...n, base: n.status === "added" ? null : n.id, target: n.id })),
    externals: [external("requests", "requests")],
    edges: [...model.edges, edge("a.py#class:User", "requests", { external: true })],
  });

  beforeEach(() => openSymbolComparison.mockReset());

  it("pins a component and opens its comparison on right-click", async () => {
    await renderReady(traced);
    fireEvent.contextMenu(box(/^User/));
    expect(useArchitectureStore.getState().pinned).toBe("a.py#class:User");
    expect(openSymbolComparison).toHaveBeenCalledWith("session-1", 7, "a.py#class:User", "a.py#class:User", null);
  });

  it("opens a member's comparison from its row, by B's identifier unless deleted", async () => {
    await renderReady(traced);
    const row = document.querySelector('[data-target="row"][data-id="method:rename"]');
    expect(row).not.toBeNull();
    fireEvent.contextMenu(row as Element);
    expect(openSymbolComparison).toHaveBeenCalledWith("session-1", 7, "a.py#class:User", "a.py#class:User", {
      id: "method:rename",
      inTarget: true,
    });
  });

  it("compares the focused component with Shift+Enter, and only pins with Enter", async () => {
    await renderReady(traced);
    fireEvent.keyDown(box(/^Admin/), { key: "Enter" });
    expect(openSymbolComparison).not.toHaveBeenCalled();
    fireEvent.keyDown(box(/^Admin/), { key: "Enter", shiftKey: true });
    expect(openSymbolComparison).toHaveBeenCalledWith("session-1", 7, null, "b.py#class:Admin", null);
  });

  it("explains that an external has no source instead of opening anything", async () => {
    useMainStore.setState({ notice: null });
    await renderReady(traced);
    const placeholder = document.querySelector('[data-target="node"][data-id="requests"]');
    expect(placeholder).not.toBeNull();
    fireEvent.contextMenu(placeholder as Element);
    expect(openSymbolComparison).not.toHaveBeenCalled();
    expect(useMainStore.getState().notice).toMatch(/outside the repository/);
  });

  it("compares the active outline row with Shift+Enter", async () => {
    await renderReady(traced);
    fireEvent.click(screen.getByRole("radio", { name: "Outline" }));
    const tree = screen.getByRole("tree", { name: "Architecture outline" });
    fireEvent.click(screen.getByRole("treeitem", { name: /^User/ }));
    fireEvent.keyDown(tree, { key: "Enter", shiftKey: true });
    expect(openSymbolComparison).toHaveBeenCalledWith("session-1", 7, "a.py#class:User", "a.py#class:User", null);
  });

  it("offers Compare code for the pinned component and each member", async () => {
    getArchitecture.mockResolvedValue(traced);
    useMainStore.setState({ comparison: { status: "idle" }, session: null });
    await act(() => useArchitectureStore.getState().request("session-1", 7));
    useArchitectureStore.getState().pin("a.py#class:User");
    render(<ArchitectureDetails />);
    fireEvent.click(screen.getByRole("button", { name: "Compare code" }));
    expect(openSymbolComparison).toHaveBeenLastCalledWith("session-1", 7, "a.py#class:User", "a.py#class:User", null);
    fireEvent.click(screen.getByRole("button", { name: "Compare code of name" }));
    expect(openSymbolComparison).toHaveBeenLastCalledWith("session-1", 7, "a.py#class:User", "a.py#class:User", {
      id: "field:name",
      inTarget: true,
    });
  });
});

describe("ArchitectureDetails", () => {
  it("lists the pinned declaration's members and relationships, and reveals a related one", async () => {
    getArchitecture.mockResolvedValue(model);
    useMainStore.setState({ comparison: { status: "idle" } });
    await act(() => useArchitectureStore.getState().request("session-1", 7));
    useArchitectureStore.getState().pin("b.py#class:Admin");
    render(<ArchitectureDetails />);
    expect(screen.getByRole("heading", { name: /Admin/ })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Outgoing" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "User" }));
    expect(useArchitectureStore.getState().pinned).toBe("a.py#class:User");
    expect(useArchitectureStore.getState().revealRequest?.id).toBe("a.py#class:User");
    expect(await screen.findByText("+ rename()")).toBeInTheDocument();
  });

  it("explains the notation when nothing is pinned", () => {
    useMainStore.setState({ comparison: { status: "idle" } });
    render(<ArchitectureDetails />);
    expect(screen.getByRole("heading", { name: "How to read this" })).toBeInTheDocument();
    expect(screen.getByText("Generalization")).toBeInTheDocument();
  });
});

describe("manual arrangement", () => {
  beforeEach(() => {
    // jsdom has no pointer capture.
    if (!("setPointerCapture" in Element.prototype)) {
      Object.assign(Element.prototype, {
        setPointerCapture() {},
        releasePointerCapture() {},
        hasPointerCapture: () => false,
      });
    }
  });

  const boxAt = (name: RegExp) => {
    const rect = box(name).querySelector("rect.box");
    return { x: Number(rect?.getAttribute("x")), y: Number(rect?.getAttribute("y")) };
  };
  const frameAt = (id: string) => {
    const rect = document.querySelector(`[data-target="group"][data-id="${id}"] rect.frame`);
    return { x: Number(rect?.getAttribute("x")), y: Number(rect?.getAttribute("y")) };
  };
  // Saved offsets are whole units.
  const near = (actual: number, expected: number) => expect(Math.abs(actual - expected)).toBeLessThanOrEqual(0.5);

  it("moves a component by dragging it in move mode and saves where it went", async () => {
    await renderReady();
    const before = boxAt(/^Audit, Unchanged/);
    const move = screen.getByRole("button", { name: "Move components" });
    fireEvent.click(move);
    expect(move).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByText(/^Moving components/)).toBeInTheDocument();
    const target = box(/^Audit, Unchanged/).querySelector("rect.box");
    if (!target) throw new Error("no box");
    fireEvent.pointerDown(target, { pointerId: 1, button: 0, clientX: 100, clientY: 100 });
    fireEvent.pointerMove(target, { pointerId: 1, clientX: 130, clientY: 100 });
    expect(document.querySelector(".diagram-ghost")).not.toBeNull();
    fireEvent.pointerUp(target, { pointerId: 1, clientX: 160, clientY: 100 });
    expect(document.querySelector(".diagram-ghost")).toBeNull();
    await waitFor(() => near(boxAt(/^Audit, Unchanged/).x, before.x + 60));
    expect(boxAt(/^Audit, Unchanged/).y).toBe(before.y);
    const frame = frameAt("module:b.py#");
    const after = boxAt(/^Audit, Unchanged/);
    expect(saveArrangement).toHaveBeenCalledWith("session-1", {
      "b.py#class:Audit": { frame: "module:b.py#", dx: after.x - frame.x, dy: after.y - frame.y },
    });
    expect(screen.getByText("Moved Audit.")).toBeInTheDocument();
    // Moving does not pin.
    expect(box(/^Audit, Unchanged/)).toHaveAttribute("aria-pressed", "false");
    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(move).toHaveAttribute("aria-pressed", "false");
  });

  it("pans instead of moving outside move mode", async () => {
    await renderReady();
    const before = boxAt(/^Audit, Unchanged/);
    const target = box(/^Audit, Unchanged/).querySelector("rect.box");
    if (!target) throw new Error("no box");
    fireEvent.pointerDown(target, { pointerId: 1, button: 0, clientX: 100, clientY: 100 });
    fireEvent.pointerMove(target, { pointerId: 1, clientX: 160, clientY: 100 });
    fireEvent.pointerUp(target, { pointerId: 1, clientX: 160, clientY: 100 });
    expect(boxAt(/^Audit, Unchanged/)).toEqual(before);
    expect(saveArrangement).not.toHaveBeenCalled();
  });

  it("moves the selected component with the arrow keys in move mode", async () => {
    const canvas = await renderReady();
    const before = boxAt(/^Audit, Unchanged/);
    fireEvent.click(box(/^Audit, Unchanged/));
    fireEvent.keyDown(canvas, { key: "m" });
    expect(screen.getByRole("button", { name: "Move components" })).toHaveAttribute("aria-pressed", "true");
    fireEvent.keyDown(canvas, { key: "ArrowRight", shiftKey: true });
    await waitFor(() => near(boxAt(/^Audit, Unchanged/).x, before.x + 40));
    fireEvent.keyDown(canvas, { key: "ArrowRight" });
    await waitFor(() => near(boxAt(/^Audit, Unchanged/).x, before.x + 48));
    expect(boxAt(/^Audit, Unchanged/).y).toBe(before.y);
  });

  it("draws components where the repository's saved positions put them", async () => {
    getArrangement.mockResolvedValue({ "b.py#class:Audit": { frame: "module:b.py#", dx: 300, dy: 45 } });
    await renderReady();
    expect(getArrangement).toHaveBeenCalledWith("session-1");
    await waitFor(() => expect(boxAt(/^Audit, Unchanged/).x - frameAt("module:b.py#").x).toBe(300));
    expect(boxAt(/^Audit, Unchanged/).y - frameAt("module:b.py#").y).toBe(45);
  });

  it("explains saved positions that no longer apply and can forget them", async () => {
    getArrangement.mockResolvedValue({ "b.py#class:Audit": { frame: "module:a.py#", dx: 30, dy: 50 } });
    await renderReady();
    const notice = await screen.findByText("1 saved position no longer applies and is not used.");
    fireEvent.click(screen.getByRole("button", { name: "Use automatic positions" }));
    await waitFor(() => expect(saveArrangement).toHaveBeenLastCalledWith("session-1", {}));
    expect(notice).not.toBeInTheDocument();
  });

  it("gives positions back to the automatic layout, and can undo a reset", async () => {
    const audit = { frame: "module:b.py#", dx: 300, dy: 45 };
    const old = { frame: null, dx: 40, dy: 40 };
    getArrangement.mockResolvedValue({ "b.py#class:Audit": audit, "gone.py#class:Old": old });
    await renderReady();
    const arrange = screen.getByRole("button", { name: "Arrange automatically" });
    await waitFor(() => expect(arrange).toBeEnabled());
    fireEvent.click(arrange);
    await waitFor(() => expect(saveArrangement).toHaveBeenLastCalledWith("session-1", { "gone.py#class:Old": old }));
    expect(arrange).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "Reset layout" }));
    await waitFor(() => expect(saveArrangement).toHaveBeenLastCalledWith("session-1", {}));
    expect(screen.getByText("Forgot 1 saved position.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Reset layout" })).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(saveArrangement).toHaveBeenLastCalledWith("session-1", { "gone.py#class:Old": old }));
    expect(screen.queryByText("Forgot 1 saved position.")).not.toBeInTheDocument();
  });
});
