import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { useMainStore } from "../../app/store";
import { ipc } from "../../services/ipc";
import type { CommitChangesDto } from "../../types/generated/CommitChangesDto";
import type { HistoryRowDto } from "../../types/generated/HistoryRowDto";
import { useArchitectureStore } from "../architecture/store";
import { diagram, node } from "../architecture/testDiagram";
import { useCommitChanges } from "./commitChanges";
import { HistoryPanel } from "./HistoryPanel";

vi.mock("@tauri-apps/plugin-dialog", () => ({ ask: vi.fn(), open: vi.fn() }));
vi.mock("../../services/ipc", () => ({
  ipc: { getCommitChanges: vi.fn(), getCommitDetails: vi.fn(), getHistoryPage: vi.fn() },
  toAppError: (error: unknown) => error,
}));

const ID = "a".repeat(40);
const PARENT = "b".repeat(40);

const row: HistoryRowDto = {
  id: ID,
  shortId: "aaaaaaa",
  parents: [PARENT],
  lane: 0,
  color: 0,
  width: 1,
  segments: [],
  isMerge: false,
  shallowBoundary: false,
  subject: "Add accounts",
  author: { name: "Ada", email: "ada@example.com", time: 1_800_000_000, tzOffsetMinutes: 60 },
  refs: [],
  isHead: true,
};

const changes: CommitChangesDto = {
  commit: ID,
  parent: PARENT,
  components: [
    {
      id: "app/user.py#class:User",
      target: "app/user.py#class:User",
      name: "User",
      qualifiedName: "app.user.User",
      kind: "class",
      path: "app/user.py",
      status: "added",
      lines: { added: 12, removed: 0 },
    },
    {
      id: "app/old.py#class:Legacy",
      target: "app/old.py#class:Legacy",
      name: "Legacy",
      qualifiedName: "app.old.Legacy",
      kind: "class",
      path: "app/old.py",
      status: "modified",
      lines: { added: 1, removed: 3 },
    },
  ],
  total: 2,
  added: 1,
  deleted: 0,
  modified: 1,
  unknown: 0,
  limited: false,
};

const selectA = vi.fn(() => Promise.resolve());
const selectB = vi.fn(() => Promise.resolve());

beforeEach(() => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  vi.mocked(ipc.getCommitChanges).mockReset().mockResolvedValue(changes);
  vi.mocked(ipc.getCommitDetails)
    .mockReset()
    .mockResolvedValue({
      id: ID,
      tree: "c".repeat(40),
      parents: [PARENT],
      author: row.author,
      committer: row.author,
      message: "Add accounts\n\nUsers can now sign in.",
      shallowBoundary: false,
    });
  useCommitChanges.getState().reset();
  useArchitectureStore.setState({ shown: diagram({ nodes: [node("app/user.py#class:User")] }) });
  useMainStore.setState({
    session: {
      id: "s1",
      repository: {} as never,
      refs: { head: { state: "branch", refName: "refs/heads/main", commit: ID }, refs: [] },
    },
    selection: null,
    history: { total: 1, rows: new Map([[0, row]]), loadingOffsets: new Set(), error: null },
    selectA,
    selectB,
  });
});

afterEach(() => {
  vi.useRealTimers();
});

describe("HistoryPanel", () => {
  it("asks for a hovered commit's changes after a pause, without selecting it", async () => {
    render(<HistoryPanel />);
    const commit = screen.getByText("Add accounts").closest(".commit-row") as HTMLElement;
    fireEvent.mouseEnter(commit);
    fireEvent.mouseLeave(commit);
    await act(() => vi.advanceTimersByTimeAsync(200));
    expect(ipc.getCommitChanges).not.toHaveBeenCalled();

    fireEvent.mouseEnter(commit);
    await act(() => vi.advanceTimersByTimeAsync(200));
    expect(ipc.getCommitChanges).toHaveBeenCalledWith("s1", ID);
    expect(useCommitChanges.getState().hovered).toBe(ID);
    expect(await within(commit).findByLabelText("2 changed components")).toBeTruthy();
    expect(commit.title).toContain("A app.user.User (+12 −0)");
    expect(commit.title).toContain(`Compared with the first parent, ${PARENT.slice(0, 7)}.`);
    expect(selectA).not.toHaveBeenCalled();
    expect(selectB).not.toHaveBeenCalled();

    fireEvent.mouseLeave(commit);
    expect(useCommitChanges.getState().hovered).toBeNull();
  });

  it("shows a commit's details and the changes the current diagram does not have", async () => {
    render(<HistoryPanel />);
    fireEvent.click(screen.getByRole("button", { name: "Details of commit aaaaaaa" }));
    const dialog = await screen.findByRole("dialog", { name: "Commit aaaaaaa" });
    expect(selectA).not.toHaveBeenCalled();
    expect(within(dialog).getByText(ID)).toBeTruthy();
    expect(await within(dialog).findByText(/Users can now sign in\./)).toBeTruthy();
    expect(within(dialog).getByText(PARENT.slice(0, 7))).toBeTruthy();
    expect(await within(dialog).findByText("app.user.User")).toBeTruthy();
    const missing = within(dialog).getByRole("heading", { name: "Not in the current diagram" });
    expect(missing.nextElementSibling?.textContent).toContain("app.old.Legacy");
    expect(missing.nextElementSibling?.textContent).not.toContain("app.user.User");
  });

  it("says when a commit's changes are unknown instead of counting zero", async () => {
    vi.mocked(ipc.getCommitChanges).mockResolvedValue({
      ...changes,
      components: [],
      total: 0,
      added: 0,
      modified: 0,
      unavailable: "The parent commit is not available locally.",
    });
    render(<HistoryPanel />);
    const commit = screen.getByText("Add accounts").closest(".commit-row") as HTMLElement;
    fireEvent.focus(commit);
    await act(() => vi.advanceTimersByTimeAsync(200));
    expect(await within(commit).findByLabelText("Changed components unknown")).toBeTruthy();
    expect(commit.title).toContain("Changed components: unknown. The parent commit is not available locally.");
    expect(within(commit).queryByLabelText("0 changed components")).toBeNull();
  });
});
