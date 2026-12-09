import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { ipc } from "../services/ipc";
import type { CompareWindowDto } from "../types/generated/CompareWindowDto";
import type { EndpointLabel } from "../types/generated/EndpointLabel";
import type { FileDiffDto } from "../types/generated/FileDiffDto";
import type { SymbolDiffDto } from "../types/generated/SymbolDiffDto";
import { CompareApp } from "./CompareApp";

// Events are delivered by `emit` below.
const listeners = new Map<string, (event: { payload: unknown }) => void>();
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((name: string, handler: (event: { payload: unknown }) => void) => {
    listeners.set(name, handler);
    // Unlistening is asynchronous: remove only this handler, never one registered since.
    return Promise.resolve(() => {
      if (listeners.get(name) === handler) listeners.delete(name);
    });
  }),
}));
function emit(name: string, payload: unknown) {
  act(() => listeners.get(name)?.({ payload }));
}
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ setTitle: () => Promise.resolve(), close: () => Promise.resolve() }),
}));
vi.mock("../services/ipc", () => ({
  ipc: {
    getEnvironment: vi.fn(),
    compareWindowState: vi.fn(),
    compareWindowRefs: vi.fn(),
    compareWindowFile: vi.fn(),
    compareWindowOpenInEditor: vi.fn(),
    compareWindowRefresh: vi.fn(),
    compareWindowSetMode: vi.fn(),
    compareWindowSetSelection: vi.fn(),
    getLiveState: vi.fn(),
  },
  events: {
    settingsChanged: "settings-changed",
    mainComparisonChanged: "main-comparison-changed",
    repositoryChanged: "repository-changed",
    liveStateChanged: "live-state-changed",
  },
  toAppError: (error: unknown) => error,
}));

const head: EndpointLabel = { endpoint: { kind: "head" }, title: "main", commit: "abcdef1234", unborn: false, capturedAtMs: 0 };
const tree: EndpointLabel = { endpoint: { kind: "workingTree" }, title: "Working tree", commit: null, unborn: false, capturedAtMs: 0 };

const symbol: SymbolDiffDto = {
  name: "User",
  qualifiedName: "app::model::User",
  formerQualifiedName: null,
  kind: "struct",
  language: "rust",
  member: null,
  status: "modified",
  renamed: false,
  moved: false,
  structural: false,
  partial: true,
  lines: { added: 1, removed: 1 },
  left: "present",
  right: "present",
  content: {
    type: "text",
    left: { lines: ["pub struct User {", "    a: u8,", "}"], terminators: ["lf", "lf", "lf"], bom: false },
    right: { lines: ["pub struct User {", "    a: u16,", "}"], terminators: ["lf", "lf", "lf"], bom: false },
    rows: [
      { left: 0, right: 0, hunk: null },
      { left: 1, right: 1, hunk: 0 },
      { left: 2, right: 2, hunk: null },
    ],
    hunks: [{ firstRow: 1, endRow: 2, removed: 1, added: 1 }],
    added: 1,
    removed: 1,
    eol: {
      leftLf: 3,
      leftCrlf: 0,
      leftMissingFinalNewline: false,
      rightLf: 3,
      rightCrlf: 0,
      rightMissingFinalNewline: false,
      onlyLineEndingsDiffer: false,
    },
  },
  leftNumbers: [4, 5, 6],
  rightNumbers: [4, 5, 6],
  excerpts: [
    {
      firstRow: 0,
      left: { path: "src/model.rs", firstLine: 4, lineCount: 3 },
      right: { path: "src/model.rs", firstLine: 4, lineCount: 3 },
    },
  ],
  files: [{ index: 3, oldPath: "src/model.rs", newPath: "src/model.rs" }],
};

function windowState(view: SymbolDiffDto | null): CompareWindowDto {
  return {
    sessionId: "session-1",
    oldPath: null,
    newPath: null,
    symbol: "app::model::User",
    mode: "independent",
    selection: {
      selection: { a: { kind: "head" }, b: { kind: "workingTree" } },
      effective: { base: { kind: "head" }, target: { kind: "workingTree" }, samePoint: false },
    },
    view: {
      comparisonId: 4,
      selection: {
        selection: { a: { kind: "head" }, b: { kind: "workingTree" } },
        effective: { base: { kind: "head" }, target: { kind: "workingTree" }, samePoint: false },
      },
      base: head,
      target: tree,
      diff: null,
      symbol: view,
      createdAtMs: 1,
    },
  };
}

beforeEach(() => {
  vi.mocked(ipc.getEnvironment).mockRejectedValue(new Error("no environment in tests"));
  vi.mocked(ipc.compareWindowRefs).mockRejectedValue(new Error("no refs in tests"));
  vi.mocked(ipc.compareWindowFile).mockReset();
  vi.mocked(ipc.compareWindowRefresh).mockReset();
  vi.mocked(ipc.getLiveState).mockResolvedValue({ paused: false, pending: false, mode: "events" });
});

describe("live updates", () => {
  const change = (changes: Partial<{ worktree: boolean; index: boolean; refs: boolean }>) => ({
    sessionId: "session-1",
    revision: 1,
    changes: { worktree: false, index: false, refs: false, rescan: false, ...changes },
  });

  it("refreshes an independent window when its endpoints change", async () => {
    vi.mocked(ipc.compareWindowState).mockResolvedValue(windowState(symbol));
    vi.mocked(ipc.compareWindowRefresh).mockResolvedValue(windowState(symbol));
    render(<CompareApp label="compare-1" />);
    await screen.findByRole("heading", { name: "app::model::User" });
    // A ref change cannot alter the working tree, but it moves HEAD.
    emit("repository-changed", change({ refs: true }));
    await waitFor(() => expect(ipc.compareWindowRefresh).toHaveBeenCalledTimes(1));
    emit("repository-changed", change({ worktree: true }));
    await waitFor(() => expect(ipc.compareWindowRefresh).toHaveBeenCalledTimes(2));
    // Another repository's change is not this window's.
    emit("repository-changed", { ...change({ worktree: true }), sessionId: "session-2" });
    expect(ipc.compareWindowRefresh).toHaveBeenCalledTimes(2);
  });

  it("stays as it is while updates are paused, and says so", async () => {
    vi.mocked(ipc.compareWindowState).mockResolvedValue(windowState(symbol));
    render(<CompareApp label="compare-1" />);
    await screen.findByRole("heading", { name: "app::model::User" });
    emit("live-state-changed", { paused: true, pending: false, mode: "events" });
    expect(screen.getByText(/Updates paused/)).toBeInTheDocument();
    emit("repository-changed", change({ worktree: true }));
    expect(ipc.compareWindowRefresh).not.toHaveBeenCalled();
  });

  it("leaves following and frozen windows to their own rules", async () => {
    const following = { ...windowState(symbol), mode: "follow" as const };
    vi.mocked(ipc.compareWindowState).mockResolvedValue(following);
    const { unmount } = render(<CompareApp label="compare-1" />);
    await screen.findByRole("heading", { name: "app::model::User" });
    emit("repository-changed", change({ worktree: true }));
    expect(ipc.compareWindowRefresh).not.toHaveBeenCalled();
    unmount();
    vi.mocked(ipc.compareWindowState).mockResolvedValue({ ...windowState(symbol), frozenAtMs: 5 });
    render(<CompareApp label="compare-1" />);
    await screen.findByRole("heading", { name: "app::model::User" });
    emit("repository-changed", change({ worktree: true }));
    expect(ipc.compareWindowRefresh).not.toHaveBeenCalled();
  });
});

describe("symbol comparison window", () => {
  it("shows the declaration's name, status, warnings and its excerpts with original numbers", async () => {
    vi.mocked(ipc.compareWindowState).mockResolvedValue(windowState(symbol));
    const { container } = render(<CompareApp label="compare-1" />);
    expect(await screen.findByRole("heading", { name: "app::model::User" })).toBeInTheDocument();
    expect(screen.getByText("+1 −1")).toBeInTheDocument();
    expect(screen.getByText(/Parsed with errors/)).toBeInTheDocument();
    expect(screen.getByText("A · main abcdef1 · src/model.rs")).toBeInTheDocument();
    const numbers = [...container.querySelectorAll(".pane-right .line-number")].map((el) => el.textContent);
    expect(numbers).toEqual(["4", "5", "6"]);
    expect(screen.getByRole("note")).toHaveTextContent("src/model.rs · lines 4–6");
  });

  it("shows a constituent file in full without touching A, B or the mode", async () => {
    vi.mocked(ipc.compareWindowState).mockResolvedValue(windowState(symbol));
    const full: FileDiffDto = {
      comparisonId: 4,
      file: {
        id: 3,
        old: { path: "src/model.rs", lossyPath: false, kind: "file" },
        new: { path: "src/model.rs", lossyPath: false, kind: "file" },
        status: "modified",
        modified: true,
        strategy: "samePath",
      },
      base: head,
      target: tree,
      content: { ...symbol.content },
    };
    vi.mocked(ipc.compareWindowFile).mockResolvedValue(full);
    vi.mocked(ipc.compareWindowOpenInEditor).mockResolvedValue({ outcome: "staged" });
    render(<CompareApp label="compare-1" />);
    const scope = await screen.findByRole("combobox", { name: "Show" });
    // Excerpts are not a file to open.
    expect(screen.queryByRole("button", { name: "Edit B" })).toBeNull();
    fireEvent.change(scope, { target: { value: "3" } });
    await waitFor(() => expect(ipc.compareWindowFile).toHaveBeenCalledWith(3));
    expect(await screen.findByText("A · main abcdef1 · src/model.rs")).toBeInTheDocument();
    expect(screen.queryByRole("note")).toBeNull();
    // The full file opens through this window, at the change.
    fireEvent.click(screen.getByRole("button", { name: "Edit B" }));
    await waitFor(() => expect(ipc.compareWindowOpenInEditor).toHaveBeenCalledWith("target", "displayed", 2, 3));
    expect(ipc.compareWindowSetMode).not.toHaveBeenCalled();
    expect(ipc.compareWindowSetSelection).not.toHaveBeenCalled();
  });

  it("says when the component is in neither revision", async () => {
    vi.mocked(ipc.compareWindowState).mockResolvedValue(windowState(null));
    render(<CompareApp label="compare-1" />);
    expect(await screen.findByText("Component not present in either revision")).toBeInTheDocument();
  });
});
