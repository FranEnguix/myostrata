import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { ipc } from "../../services/ipc";
import type { ManagedWorktree } from "../../types/generated/ManagedWorktree";
import { QuitDialog } from "./QuitDialog";

// Events are delivered by `emit` below.
const listeners = new Map<string, (event: { payload: unknown }) => void>();
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((name: string, handler: (event: { payload: unknown }) => void) => {
    listeners.set(name, handler);
    return Promise.resolve(() => {
      if (listeners.get(name) === handler) listeners.delete(name);
    });
  }),
}));
vi.mock("../../services/ipc", () => ({
  ipc: { prepareQuit: vi.fn(), quit: vi.fn() },
  events: { quitRequested: "quit-requested" },
}));

const prepareQuit = vi.mocked(ipc.prepareQuit);
const quit = vi.mocked(ipc.quit);

function worktree(id: string, patch: Partial<ManagedWorktree> = {}): ManagedWorktree {
  return {
    id,
    path: `/data/worktrees/${id}/project`,
    commonDir: "/project/.git",
    repositoryName: "project",
    commit: "abcdef1234567890abcdef1234567890abcdef12",
    label: "main",
    createdAtMs: 0,
    state: "protected",
    note: "It has modified files.",
    thisSession: true,
    ...patch,
  };
}

async function requestQuit() {
  await waitFor(() => expect(listeners.has("quit-requested")).toBe(true));
  act(() => listeners.get("quit-requested")?.({ payload: null }));
}

beforeEach(() => {
  listeners.clear();
  prepareQuit.mockReset();
  quit.mockReset().mockResolvedValue(null);
});

describe("QuitDialog", () => {
  it("shows nothing until the user quits, then quits at once when nothing of this session was kept", async () => {
    let finish: (kept: ManagedWorktree[]) => void = () => undefined;
    prepareQuit.mockReturnValue(new Promise((resolve) => (finish = resolve)));
    render(<QuitDialog />);
    expect(screen.queryByRole("dialog")).toBeNull();

    await requestQuit();
    expect(screen.getByRole("status")).toHaveTextContent("Removing unchanged temporary worktrees…");
    expect(screen.queryByRole("button", { name: "Quit" })).toBeNull();
    // A second request while the work runs starts nothing new.
    await requestQuit();
    expect(prepareQuit).toHaveBeenCalledTimes(1);

    act(() => finish([worktree("old", { thisSession: false })]));
    await waitFor(() => expect(quit).toHaveBeenCalledTimes(1));
  });

  it("lists the worktrees kept in this session with their paths before quitting", async () => {
    prepareQuit.mockResolvedValue([worktree("a1"), worktree("old", { thisSession: false })]);
    const writeText = vi.fn(() => Promise.resolve());
    Object.assign(navigator, { clipboard: { writeText } });
    render(<QuitDialog />);
    await requestQuit();

    expect(await screen.findByText(/1 temporary worktree from this session was kept/)).toBeInTheDocument();
    expect(screen.getByText("/data/worktrees/a1/project")).toBeInTheDocument();
    expect(screen.getByText("It has modified files.")).toBeInTheDocument();
    expect(screen.getByText("1 worktree kept in an earlier session also remains.")).toBeInTheDocument();
    expect(screen.getByText(/git worktree remove/)).toBeInTheDocument();
    expect(quit).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Copy paths" }));
    expect(writeText).toHaveBeenCalledWith("/data/worktrees/a1/project");
    fireEvent.click(screen.getByRole("button", { name: "Quit" }));
    expect(quit).toHaveBeenCalledTimes(1);
  });

  it("says so when the work could not finish, and still quits", async () => {
    prepareQuit.mockRejectedValue({ code: "INTERNAL", message: "x", retryable: false });
    render(<QuitDialog />);
    await requestQuit();
    expect(await screen.findByRole("alert")).toHaveTextContent(/could not finish its work/);
    fireEvent.click(screen.getByRole("button", { name: "Quit" }));
    expect(quit).toHaveBeenCalledTimes(1);
  });
});
