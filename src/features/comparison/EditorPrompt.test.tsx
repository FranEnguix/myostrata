import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { EditorOutcome } from "../../types/generated/EditorOutcome";
import type { OpenedWorktree } from "../../types/generated/OpenedWorktree";
import { useEditor, type OpenInEditor } from "./EditorPrompt";

function Harness({
  open,
  frozen = false,
  onChooseEditor,
}: {
  open: OpenInEditor;
  frozen?: boolean;
  onChooseEditor?: () => void;
}) {
  const editor = useEditor(open, { frozen, onChooseEditor });
  return (
    <div>
      <button type="button" onClick={() => editor.edit("A", 7)}>
        edit
      </button>
      {editor.view}
    </div>
  );
}

function outcomes(...results: (EditorOutcome | Error)[]) {
  const open = vi.fn<OpenInEditor>();
  for (const result of results) {
    if (result instanceof Error) open.mockRejectedValueOnce(result);
    else open.mockResolvedValueOnce(result);
  }
  return open;
}

const worktree: OpenedWorktree = {
  worktree: {
    id: "w1",
    path: "/data/worktrees/w1/repo",
    commonDir: "/repo/.git",
    repositoryName: "repo",
    commit: "abcdef1234567890",
    label: "main",
    createdAtMs: 0,
    state: "clean",
    note: null,
    thisSession: true,
  },
  reused: false,
  unconverted: null,
};

describe("useEditor", () => {
  it("opens exactly the displayed version and says where", async () => {
    const open = outcomes({ outcome: "opened", file: "/repo/src/a.rs", worktree: null });
    render(<Harness open={open} />);
    fireEvent.click(screen.getByText("edit"));
    expect(await screen.findByText("Opened in your editor: /repo/src/a.rs")).toBeInTheDocument();
    expect(open).toHaveBeenCalledWith("base", "displayed", 7);
  });

  it("asks before opening a working-tree file that changed", async () => {
    const open = outcomes({ outcome: "changed" }, { outcome: "opened", file: "/repo/src/a.rs", worktree: null });
    render(<Harness open={open} />);
    fireEvent.click(screen.getByText("edit"));
    fireEvent.click(await screen.findByRole("button", { name: "Open the current file" }));
    expect(await screen.findByText(/Opened in your editor/)).toBeInTheDocument();
    expect(open).toHaveBeenLastCalledWith("base", "current", 7);
  });

  it("never offers the current file in a frozen window", async () => {
    render(<Harness open={outcomes({ outcome: "changed" })} frozen />);
    fireEvent.click(screen.getByText("edit"));
    expect(await screen.findByText(/no longer matches this frozen view/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Open the current file" })).not.toBeInTheDocument();
  });

  it("offers a copy of staged content instead of opening it", async () => {
    render(<Harness open={outcomes({ outcome: "staged" })} />);
    fireEvent.click(screen.getByText("edit"));
    expect(await screen.findByRole("status")).toHaveTextContent("Copy source copies it.");
  });

  it("opens a commit's file from a temporary worktree only after confirmation", async () => {
    const open = outcomes(
      { outcome: "historical", commit: "abcdef1234567890", label: "main" },
      { outcome: "opened", file: "/data/worktrees/w1/repo/src/a.rs", worktree },
    );
    render(<Harness open={open} />);
    fireEvent.click(screen.getByText("edit"));
    expect(await screen.findByRole("dialog", { name: "Open main (abcdef1) in your editor" })).toHaveTextContent(
      "It is not a sandbox.",
    );
    expect(open).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "Open from a temporary worktree" }));
    const opened = await screen.findByRole("dialog", { name: "Opened from a temporary worktree" });
    expect(opened).toHaveTextContent("/data/worktrees/w1/repo/src/a.rs");
    expect(opened).toHaveTextContent("The worktree is ready.");
    expect(open).toHaveBeenLastCalledWith("base", "worktree", 7);
  });

  it("points to the editor setting when the editor cannot be started", async () => {
    const unavailable = Object.assign(new Error("No editor program is chosen."), {
      code: "EDITOR_UNAVAILABLE",
      retryable: false,
    });
    const choose = vi.fn();
    const { unmount } = render(<Harness open={outcomes(unavailable)} onChooseEditor={choose} />);
    fireEvent.click(screen.getByText("edit"));
    fireEvent.click(await screen.findByRole("button", { name: "Choose an editor" }));
    expect(choose).toHaveBeenCalled();
    unmount();

    render(<Harness open={outcomes(unavailable)} />);
    fireEvent.click(screen.getByText("edit"));
    expect(await screen.findByRole("alert")).toHaveTextContent("in the main window");
  });
});
