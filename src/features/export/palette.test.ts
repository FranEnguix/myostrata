import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

import { PALETTES, TOKENS, paletteFor, type Palette } from "./palette";

// Tests run from the project root.
const tokens = readFileSync(join(process.cwd(), "src", "styles", "tokens.css"), "utf8");

/** The custom properties declared in the block that starts with `selector`. */
function block(selector: string): Map<string, string> {
  const start = tokens.indexOf(`${selector} {`);
  expect(start).toBeGreaterThanOrEqual(0);
  const body = tokens.slice(start, tokens.indexOf("\n}", start));
  return new Map([...body.matchAll(/(--[a-z0-9-]+):\s*([^;]+);/g)].map((m) => [m[1] ?? "", (m[2] ?? "").trim()]));
}

describe("export palettes", () => {
  it("copy the design tokens of each theme", () => {
    const light = block(":root");
    const dark = block(':root[data-theme="dark"]');
    for (const key of Object.keys(TOKENS) as (keyof Palette)[]) {
      const token = TOKENS[key];
      const lightValue = light.get(token);
      const darkValue = dark.get(token) ?? lightValue;
      expect(String(PALETTES.light[key]), `${key} (light)`).toBe(lightValue);
      expect(String(PALETTES.dark[key]), `${key} (dark)`).toBe(darkValue);
    }
  });

  it("resolves the current theme", () => {
    expect(paletteFor("current", "dark")).toBe(PALETTES.dark);
    expect(paletteFor("light", "dark")).toBe(PALETTES.light);
  });
});
