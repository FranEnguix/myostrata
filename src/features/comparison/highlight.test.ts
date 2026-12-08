import { describe, expect, it } from "vitest";

import { highlightLines, languageForPath, type Language, type Token } from "./highlight";

const joined = (tokens: Token[][]) => tokens.map((line) => line.map((t) => t.text).join(""));
const kindOf = (tokens: Token[], text: string) => tokens.find((t) => t.text.includes(text))?.kind;

describe("languageForPath", () => {
  it("maps extensions case-insensitively and falls back to plain text", () => {
    expect(languageForPath("src/main.RS")).toBe("rust");
    expect(languageForPath("a/b/c.tsx")).toBe("typescript");
    expect(languageForPath("config.yml")).toBe("yaml");
    expect(languageForPath("Makefile")).toBe("plain");
    expect(languageForPath(".bashrc")).toBe("plain");
    expect(languageForPath(null)).toBe("plain");
  });
});

describe("highlightLines", () => {
  const samples: Record<Language, string[]> = {
    rust: ['fn main() { let s = r#"raw "quoted""#; /* a /* nested */ still */', "    println!(\"{}\", 'x'); }"],
    python: ['def f(x):  # note', '    return rb"\\d" + """multi', 'line""" + f"{x}"'],
    javascript: ["const a = `tmpl", "${b}` // done", "/* c */ let d = 0x1F;"],
    typescript: ["interface A { b: string }", "type C = A | null;"],
    json: ['{ "key": "value", "n": 1.5e3, "ok": true }'],
    yaml: ["name: demo  # comment", "- item: 'a: b'", "url: http://x#y"],
    shell: ['echo "$HOME" ${PATH} # done', "case $x in a) ;; esac"],
    plain: ["any text", "", "\tindented"],
  };

  for (const [language, lines] of Object.entries(samples) as [Language, string[]][]) {
    it(`preserves the exact text of ${language} lines`, () => {
      expect(joined(highlightLines(lines, language))).toEqual(lines);
    });
  }

  it("carries nested Rust block comments across lines", () => {
    const tokens = highlightLines(["/* outer /* inner */", "still comment */ fn x() {}"], "rust");
    expect(tokens[1]?.[0]).toEqual({ text: "still comment */", kind: "comment" });
    expect(kindOf(tokens[1] ?? [], "fn")).toBe("keyword");
  });

  it("keeps Rust raw strings open until the matching hashes", () => {
    const tokens = highlightLines(['let s = r##"a "# b', 'c"##; let t = 1;'], "rust");
    expect(tokens[1]?.[0]).toEqual({ text: 'c"##', kind: "string" });
    expect(kindOf(tokens[1] ?? [], "1")).toBe("number");
  });

  it("distinguishes Rust char literals from lifetimes", () => {
    const [line] = highlightLines(["fn f<'a>(c: char) -> bool { c == 'x' }"], "rust");
    expect(kindOf(line ?? [], "'x'")).toBe("string");
    expect(line?.some((t) => t.text.includes("'a") && t.kind === "string")).toBe(false);
  });

  it("continues Python triple-quoted strings across lines", () => {
    const tokens = highlightLines(['x = """start', "middle # not a comment", 'end""" # comment'], "python");
    expect(tokens[1]).toEqual([{ text: "middle # not a comment", kind: "string" }]);
    expect(kindOf(tokens[2] ?? [], "# comment")).toBe("comment");
  });

  it("ends an unterminated single-line string at the end of its line", () => {
    const tokens = highlightLines(['x = "open', "y = 1"], "python");
    expect(kindOf(tokens[1] ?? [], "1")).toBe("number");
  });

  it("marks JSON object keys and YAML keys", () => {
    const [json] = highlightLines(['{"key": "value"}'], "json");
    expect(kindOf(json ?? [], "key")).toBe("type");
    expect(kindOf(json ?? [], "value")).toBe("string");
    const [yaml] = highlightLines(["  name: value"], "yaml");
    expect(kindOf(yaml ?? [], "name")).toBe("type");
  });

  it("treats # in shell as a comment only at a word boundary", () => {
    const [line] = highlightLines(["echo a#b # real"], "shell");
    expect(kindOf(line ?? [], "a#b")).not.toBe("comment");
    expect(kindOf(line ?? [], "# real")).toBe("comment");
  });

  it("classifies calls, types and keywords", () => {
    const [line] = highlightLines(["const value = new Map(compute(1));"], "typescript");
    expect(kindOf(line ?? [], "const")).toBe("keyword");
    expect(kindOf(line ?? [], "Map")).toBe("function");
    expect(kindOf(line ?? [], "compute")).toBe("function");
  });
});
