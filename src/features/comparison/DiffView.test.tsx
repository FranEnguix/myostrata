import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { FileDiffContent } from "../../types/generated/FileDiffContent";
import type { Excerpt } from "../../types/generated/Excerpt";
import type { Terminator } from "../../types/generated/Terminator";
import { DiffView, editLine, exactSource, excerptBoundaries, excerptSource, maxColumns } from "./DiffView";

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

// Two excerpts of one declaration: its own lines and an impl block further down.
const symbolContent: Extract<FileDiffContent, { type: "text" }> = {
  type: "text",
  left: { lines: ["struct S {", "}", "impl S {", "}"], terminators: ["lf", "lf", "lf", "none"], bom: false },
  right: { lines: ["struct S {", "}", "impl S {", "}"], terminators: ["lf", "lf", "lf", "lf"], bom: false },
  rows: [
    { left: 0, right: 0, hunk: null },
    { left: 1, right: 1, hunk: null },
    { left: 2, right: 2, hunk: null },
    { left: 3, right: 3, hunk: null },
  ],
  hunks: [],
  added: 0,
  removed: 0,
  eol: {
    leftLf: 3,
    leftCrlf: 0,
    leftMissingFinalNewline: true,
    rightLf: 4,
    rightCrlf: 0,
    rightMissingFinalNewline: false,
    onlyLineEndingsDiffer: false,
  },
};
const symbolExcerpts: Excerpt[] = [
  {
    firstRow: 0,
    left: { path: "s.rs", firstLine: 1, lineCount: 2 },
    right: { path: "s.rs", firstLine: 1, lineCount: 2 },
  },
  {
    firstRow: 2,
    left: { path: "s.rs", firstLine: 10, lineCount: 2 },
    right: { path: "t.rs", firstLine: 3, lineCount: 2 },
  },
];

describe("excerpts", () => {
  it("copies separate excerpts each on their own lines", () => {
    expect(excerptSource(symbolContent.left, [2, 2])).toBe("struct S {\n}\nimpl S {\n}");
    // An excerpt ending a file without a newline still ends its own line.
    const endOfFile = { ...symbolContent.left, terminators: ["lf", "none", "lf", "lf"] as Terminator[] };
    expect(excerptSource(endOfFile, [2, 2])).toBe("struct S {\n}\nimpl S {\n}\n");
  });

  it("labels a new file, skipped lines and an absent side", () => {
    expect(excerptBoundaries(symbolExcerpts, "left")).toEqual(["file", "gap"]);
    expect(excerptBoundaries(symbolExcerpts, "right")).toEqual(["file", "file"]);
    const contiguous: Excerpt[] = [
      { firstRow: 0, left: { path: "a", firstLine: 1, lineCount: 2 }, right: null },
      { firstRow: 2, left: { path: "a", firstLine: 3, lineCount: 1 }, right: null },
    ];
    expect(excerptBoundaries(contiguous, "left")).toEqual(["file", "contiguous"]);
    expect(excerptBoundaries(contiguous, "right")).toEqual(["absent", "absent"]);
  });

  it("shows original line numbers and where each excerpt comes from", () => {
    const { container } = render(
      <DiffView
        content={symbolContent}
        leftLabel="A"
        rightLabel="B"
        leftPresent
        rightPresent
        mode="split"
        wrap
        ratio={50}
        onRatioChange={vi.fn()}
        numbers={{ left: [1, 2, 10, 11], right: [1, 2, 3, 4] }}
        excerpts={symbolExcerpts}
      />,
    );
    const numbers = [...container.querySelectorAll(".pane-left .line-number")].map((el) => el.textContent);
    expect(numbers).toEqual(["1", "2", "10", "11"]);
    const labels = screen.getAllByRole("note");
    expect(labels).toHaveLength(2);
    expect(labels[1]).toHaveAccessibleName("A: s.rs, lines 10–11; B: t.rs, lines 3–4");
    expect(labels[1]).toHaveTextContent("⋯ lines 10–11");
    expect(labels[1]).toHaveTextContent("t.rs · lines 3–4");
    // Labels are not rows: hunk navigation and scroll anchors ignore them.
    expect(container.querySelectorAll("[data-row]")).toHaveLength(4);
    expect(screen.getByRole("button", { name: "Copy excerpts A" })).toBeInTheDocument();
  });
});

describe("Edit A / Edit B", () => {
  it("opens each side where the selected change, or the first one, is", () => {
    expect(editLine(content, null, "left")).toBe(2);
    expect(editLine(content, 0, "right")).toBe(2);
    // The second change only adds a line: A opens at the nearest line before it.
    expect(editLine(content, 1, "left")).toBe(3);
    expect(editLine(content, 1, "right")).toBe(4);
    expect(editLine(content, 0, "left", { left: [10, 11, 12], right: [] })).toBe(11);
    expect(editLine(symbolContent, null, "left")).toBeNull();
  });

  it("offers editing only with a handler, and only for a side that exists", () => {
    const onEdit = vi.fn();
    const { rerender } = renderDiff();
    expect(screen.queryByRole("button", { name: "Edit A" })).not.toBeInTheDocument();
    rerender(
      <DiffView
        content={content}
        leftLabel="A side"
        rightLabel="B side"
        leftPresent={false}
        rightPresent
        mode="split"
        wrap
        ratio={50}
        onRatioChange={vi.fn()}
        onEdit={onEdit}
      />,
    );
    expect(screen.getByRole("button", { name: "Edit A" })).toBeDisabled();
    const next = screen.getByRole("button", { name: /next change/i });
    fireEvent.click(next);
    fireEvent.click(next);
    fireEvent.click(screen.getByRole("button", { name: "Edit B" }));
    expect(onEdit).toHaveBeenCalledWith("B", 4);
  });

  it("offers editing for content that is not shown as text", () => {
    const onEdit = vi.fn();
    render(
      <DiffView
        content={{
          type: "noText",
          leftKind: "binary",
          rightKind: "binary",
          leftUnavailable: null,
          rightUnavailable: null,
          limit: null,
        }}
        leftLabel="A"
        rightLabel="B"
        leftPresent
        rightPresent
        mode="split"
        wrap
        ratio={50}
        onRatioChange={vi.fn()}
        onEdit={onEdit}
        editBusy={false}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Edit A" }));
    expect(onEdit).toHaveBeenCalledWith("A", null);
  });
});
