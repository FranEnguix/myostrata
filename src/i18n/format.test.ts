import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { describe, expect, it } from "vitest";

import { formatGitTime, formatNumber } from "./format";

describe("formats", () => {
  it("groups numbers and keeps only the fractions asked for", () => {
    expect(formatNumber(1234567)).toBe("1,234,567");
    expect(formatNumber(6.25, 1)).toBe("6.3");
  });

  it("shows a Git time in the timezone the commit recorded, not the system's", () => {
    // 2026-12-09 12:00:00 UTC.
    const seconds = Date.UTC(2026, 11, 9, 12, 0, 0) / 1000;
    expect(formatGitTime(seconds, 120)).toBe("Dec 9, 2026, 2:00 PM UTC+02:00");
    expect(formatGitTime(seconds, -330)).toBe("Dec 9, 2026, 6:30 AM UTC−05:30");
    expect(formatGitTime(seconds, 0)).toBe("Dec 9, 2026, 12:00 PM UTC+00:00");
  });
});

/** Source files of the interface, without tests, generated types and the localization folder. */
function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return name === "generated" || name === "i18n" ? [] : sources(path);
    return /\.tsx?$/.test(name) && !/\.test\.tsx?$/.test(name) ? [path] : [];
  });
}

describe("localization", () => {
  const root = join(process.cwd(), "src");
  const files = sources(root).map((path) => ({ path: relative(root, path), text: readFileSync(path, "utf8") }));

  it("formats numbers and dates only through the localization folder", () => {
    const found = files.filter(({ text }) => /toLocale(Date|Time)?String\(|Intl\.|toISOString\(|"en-US"/.test(text));
    expect(found.map(({ path }) => path)).toEqual([]);
  });

  it("keeps labels and tooltips in the localization resource", () => {
    // A literal label, tooltip, placeholder or alternative text starting with a letter.
    const literal = /\s(aria-label|title|placeholder|alt)="[A-Za-z]/;
    const found = files.filter(({ text }) => literal.test(text));
    expect(found.map(({ path }) => path)).toEqual([]);
  });
});
