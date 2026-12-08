import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { FileDiffContent } from "../../types/generated/FileDiffContent";
import { DiffView, exactSource, maxColumns } from "./DiffView";

const content: Extract<FileDiffContent, { type: "text" }> = {
  type: "text",
  left: { lines: ["one", "two", "three"], terminators: ["crLf", "lf", "none"], bom: true },
  right: { lines: ["one", "TWO", "three", "four"], terminators: ["lf", "lf", "lf", "lf"], bom: false },
  rows: [
    { left: 0, right: 0, hunk: null },
    { left: 1, right: 1, hunk: 0 },
    { left: 2, right: 2, hunk: null },
    { left: null, right: 3, hunk: 1 },
  ],
  hunks: [
    { firstRow: 1, endRow: 2, removed: 1, added: 1 },
    { firstRow: 3, endRow: 4, removed: 0, added: 1 },
  ],
  added: 2,
  removed: 1,
  eol: {
    leftLf: 1,
    leftCrlf: 1,
    leftMissingFinalNewline: true,
    rightLf: 4,
    rightCrlf: 0,
    rightMissingFinalNewline: false,
    onlyLineEndingsDiffer: false,
  },
};

function renderDiff(mode: "split" | "left" | "right" = "split") {
  return render(
    <DiffView
      content={content}
      leftLabel="A side"
      rightLabel="B side"
      leftPresent
      rightPresent
      mode={mode}
      wrap
      ratio={50}
      onRatioChange={vi.fn()}
    />,
  );
}

describe("exactSource", () => {
  it("restores original line endings and the byte order mark", () => {
    expect(exactSource(content.left)).toBe("﻿one\r\ntwo\nthree");
    expect(exactSource(content.right)).toBe("one\nTWO\nthree\nfour\n");
  });
});

describe("maxColumns", () => {
  it("counts tabs as four columns", () => {
    expect(maxColumns({ lines: ["ab", "\tx"], terminators: ["lf", "lf"], bom: false })).toBe(5);
  });
});

describe("DiffView", () => {
  it("shows the change count before a hunk is selected", () => {
    renderDiff();
    expect(screen.getByText("2 changes")).toBeInTheDocument();
  });

  it("navigates hunks cyclically", () => {
    renderDiff();
    const next = screen.getByRole("button", { name: /next change/i });
    fireEvent.click(next);
    expect(screen.getByText("1 of 2")).toBeInTheDocument();
    fireEvent.click(next);
    expect(screen.getByText("2 of 2")).toBeInTheDocument();
    fireEvent.click(next);
    expect(screen.getByText("1 of 2")).toBeInTheDocument();
  });

  it("drops filler rows but keeps original numbering in a single-pane view", () => {
    const { container } = renderDiff("left");
    expect(container.querySelectorAll(".diff-row")).toHaveLength(3);
    expect(container.querySelectorAll(".filler")).toHaveLength(0);
  });

  it("renders hatched filler for the shorter side in split view", () => {
    const { container } = renderDiff("split");
    expect(container.querySelectorAll(".diff-row")).toHaveLength(4);
    expect(container.querySelectorAll(".filler")).toHaveLength(1);
  });

  it("marks line numbers and markers as not part of the copied text", () => {
    const { container } = renderDiff();
    for (const el of container.querySelectorAll(".line-number, .line-marker")) {
      expect(el).toHaveAttribute("aria-hidden", "true");
    }
  });

  it("reports a missing final newline", () => {
    renderDiff();
    expect(screen.getByText(/No newline at end of file/)).toHaveTextContent("(A)");
  });

  it("explains non-text content instead of showing it", () => {
    render(
      <DiffView
        content={{ type: "noText", leftKind: "binary", rightKind: "utf8", leftUnavailable: null, rightUnavailable: null, limit: null }}
        leftLabel="A"
        rightLabel="B"
        leftPresent
        rightPresent
        mode="split"
        wrap
        ratio={50}
        onRatioChange={vi.fn()}
      />,
    );
    expect(screen.getByRole("status")).toHaveTextContent("Binary content is not shown as text.");
  });
});
