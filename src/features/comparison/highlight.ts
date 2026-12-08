/**
 * Offline syntax highlighting for the diff views. A small line-oriented lexer
 * carries state across lines (block comments, multiline strings) and splits
 * each line into tokens whose texts concatenate to exactly the original line.
 * Tokens are rendered as text spans, never as HTML.
 */

export type Language = "rust" | "python" | "javascript" | "typescript" | "json" | "yaml" | "shell" | "plain";

export type TokenKind = "plain" | "keyword" | "string" | "comment" | "number" | "type" | "function";

export interface Token {
  text: string;
  kind: TokenKind;
}

const EXTENSIONS: Record<string, Language> = {
  rs: "rust",
  py: "python",
  pyi: "python",
  js: "javascript",
  mjs: "javascript",
  cjs: "javascript",
  jsx: "javascript",
  ts: "typescript",
  mts: "typescript",
  cts: "typescript",
  tsx: "typescript",
  json: "json",
  jsonc: "json",
  yml: "yaml",
  yaml: "yaml",
  sh: "shell",
  bash: "shell",
  zsh: "shell",
};

export function languageForPath(path: string | null | undefined): Language {
  if (!path) return "plain";
  const name = path.slice(path.lastIndexOf("/") + 1);
  const dot = name.lastIndexOf(".");
  if (dot <= 0) return "plain";
  return EXTENSIONS[name.slice(dot + 1).toLowerCase()] ?? "plain";
}

interface StringRule {
  open: string;
  close: string;
  multiline: boolean;
  escapes: boolean;
}

interface Spec {
  lineComments: string[];
  /** `#` starts a comment only at line start or after whitespace (shell, YAML). */
  hashNeedsBoundary?: boolean;
  block?: [string, string];
  nestedBlocks?: boolean;
  strings: StringRule[];
  keywords: Set<string>;
  constants: Set<string>;
  capitalizedTypes: boolean;
  rust?: boolean;
  pythonPrefixes?: boolean;
  shellVariables?: boolean;
  yamlKeys?: boolean;
  jsonKeys?: boolean;
}

const words = (text: string) => new Set(text.split(/\s+/).filter(Boolean));

const C_STRINGS: StringRule[] = [
  { open: '"', close: '"', multiline: false, escapes: true },
  { open: "'", close: "'", multiline: false, escapes: true },
  { open: "`", close: "`", multiline: true, escapes: true },
];

const JS_KEYWORDS =
  "async await break case catch class const continue debugger default delete do else export extends finally for from function get if import in instanceof let new of return set static super switch this throw try typeof var void while with yield";

const SPECS: Record<Exclude<Language, "plain">, Spec> = {
  rust: {
    lineComments: ["//"],
    block: ["/*", "*/"],
    nestedBlocks: true,
    strings: [{ open: '"', close: '"', multiline: true, escapes: true }],
    keywords: words(
      "as async await break const continue crate dyn else enum extern fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait type unsafe use where while yield macro_rules union",
    ),
    constants: words("true false None Some Ok Err"),
    capitalizedTypes: true,
    rust: true,
  },
  python: {
    lineComments: ["#"],
    strings: [
      { open: '"""', close: '"""', multiline: true, escapes: true },
      { open: "'''", close: "'''", multiline: true, escapes: true },
      { open: '"', close: '"', multiline: false, escapes: true },
      { open: "'", close: "'", multiline: false, escapes: true },
    ],
    keywords: words(
      "and as assert async await break class continue def del elif else except finally for from global if import in is lambda match case nonlocal not or pass raise return try while with yield self cls",
    ),
    constants: words("True False None"),
    capitalizedTypes: true,
    pythonPrefixes: true,
  },
  javascript: {
    lineComments: ["//"],
    block: ["/*", "*/"],
    strings: C_STRINGS,
    keywords: words(JS_KEYWORDS),
    constants: words("true false null undefined NaN Infinity"),
    capitalizedTypes: true,
  },
  typescript: {
    lineComments: ["//"],
    block: ["/*", "*/"],
    strings: C_STRINGS,
    keywords: words(
      `${JS_KEYWORDS} abstract as asserts declare enum implements interface is keyof namespace override private protected public readonly satisfies type unique infer`,
    ),
    constants: words("true false null undefined NaN Infinity"),
    capitalizedTypes: true,
  },
  json: {
    lineComments: ["//"],
    block: ["/*", "*/"],
    strings: [{ open: '"', close: '"', multiline: false, escapes: true }],
    keywords: new Set(),
    constants: words("true false null"),
    capitalizedTypes: false,
    jsonKeys: true,
  },
  yaml: {
    lineComments: ["#"],
    hashNeedsBoundary: true,
    strings: [
      { open: '"', close: '"', multiline: true, escapes: true },
      { open: "'", close: "'", multiline: true, escapes: false },
    ],
    keywords: new Set(),
    constants: words("true false null yes no on off True False Null ~"),
    capitalizedTypes: false,
    yamlKeys: true,
  },
  shell: {
    lineComments: ["#"],
    hashNeedsBoundary: true,
    strings: [
      { open: '"', close: '"', multiline: true, escapes: true },
      { open: "'", close: "'", multiline: true, escapes: false },
    ],
    keywords: words(
      "if then else elif fi for while until do done case esac in function return local export readonly declare set unset shift exit break continue select time",
    ),
    constants: words("true false"),
    capitalizedTypes: false,
    shellVariables: true,
  },
};

type State = { kind: "code" } | { kind: "block"; depth: number } | { kind: "string"; rule: StringRule };

const CODE: State = { kind: "code" };
const IDENT = /[A-Za-z_$][\w$]*/y;
const NUMBER = /(?:0[xX][\da-fA-F_]+|0[bB][01_]+|0[oO][0-7_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?)[A-Za-z\d_]*/y;
const SPACE = /\s+/y;
const RUST_RAW = /b?r(#*)"/y;
const RUST_CHAR = /b?'(?:\\(?:x[\da-fA-F]{2}|u\{[\da-fA-F]{1,6}\}|.)|[^\\'])'/y;
const PY_PREFIX = /(?:[rRbBuUfF]{1,2})(?=["'])/y;
const SHELL_VAR = /\$(?:\{[^}\n]*\}|[A-Za-z_]\w*|[0-9@#?*!$-])/y;
const YAML_KEY = /(\s*(?:-\s+)?)([^\s#'"{[\]][^#:]*?|"[^"]*"|'[^']*')(\s*:)(?=\s|$)/y;

function match(re: RegExp, text: string, at: number): string | null {
  re.lastIndex = at;
  const m = re.exec(text);
  return m ? m[0] : null;
}

/** Splits every line into tokens; joining a line's token texts yields the line. */
export function highlightLines(lines: readonly string[], language: Language): Token[][] {
  if (language === "plain") return lines.map((line) => (line ? [{ text: line, kind: "plain" }] : []));
  const spec = SPECS[language];
  let state: State = CODE;
  return lines.map((line) => {
    const [tokens, next] = lexLine(line, state, spec);
    state = next;
    return tokens;
  });
}

function lexLine(line: string, initial: State, spec: Spec): [Token[], State] {
  const tokens: Token[] = [];
  const push = (text: string, kind: TokenKind) => {
    if (!text) return;
    const last = tokens[tokens.length - 1];
    if (last && last.kind === kind) last.text += text;
    else tokens.push({ text, kind });
  };
  let state = initial;
  let pos = 0;

  if (spec.yamlKeys && state.kind === "code") {
    YAML_KEY.lastIndex = 0;
    const m = YAML_KEY.exec(line);
    if (m && !(m[2] ?? "").trimStart().startsWith("#")) {
      push(m[1] ?? "", "plain");
      push(m[2] ?? "", "type");
      push(m[3] ?? "", "plain");
      pos = m[0].length;
    }
  }

  while (pos < line.length) {
    if (state.kind === "block") {
      const [end, depth] = scanBlock(line, pos, state.depth, spec);
      push(line.slice(pos, end), "comment");
      pos = end;
      state = depth === 0 ? CODE : { kind: "block", depth };
      continue;
    }
    if (state.kind === "string") {
      const { rule } = state;
      const end = scanString(line, pos, rule);
      if (end < 0) {
        push(line.slice(pos), "string");
        pos = line.length;
        if (!rule.multiline) state = CODE;
      } else {
        push(line.slice(pos, end), "string");
        pos = end;
        state = CODE;
        if (spec.jsonKeys && /^\s*:/.test(line.slice(pos))) retag(tokens, "type");
      }
      continue;
    }

    const rest = line.slice(pos);
    const space = match(SPACE, line, pos);
    if (space) {
      push(space, "plain");
      pos += space.length;
      continue;
    }

    const comment = spec.lineComments.find((open) => rest.startsWith(open));
    if (comment && (!spec.hashNeedsBoundary || pos === 0 || /\s/.test(line[pos - 1] ?? ""))) {
      push(rest, "comment");
      break;
    }
    if (spec.block && rest.startsWith(spec.block[0])) {
      push(spec.block[0], "comment");
      pos += spec.block[0].length;
      state = { kind: "block", depth: 1 };
      continue;
    }

    if (spec.rust) {
      const raw = match(RUST_RAW, line, pos);
      if (raw) {
        const hashes = raw.length - raw.indexOf("r") - 2;
        push(raw, "string");
        pos += raw.length;
        state = { kind: "string", rule: { open: "", close: `"${"#".repeat(hashes)}`, multiline: true, escapes: false } };
        continue;
      }
      const ch = match(RUST_CHAR, line, pos);
      if (ch) {
        push(ch, "string");
        pos += ch.length;
        continue;
      }
      if (rest.startsWith("b\"")) {
        push("b", "string");
        pos += 1;
        continue;
      }
    }

    let prefix = "";
    if (spec.pythonPrefixes) prefix = match(PY_PREFIX, line, pos) ?? "";
    const afterPrefix = line.slice(pos + prefix.length);
    const rule = spec.strings.find((r) => afterPrefix.startsWith(r.open));
    if (rule) {
      const raw = /[rR]/.test(prefix);
      const open = prefix + rule.open;
      push(open, "string");
      pos += open.length;
      state = { kind: "string", rule: raw ? { ...rule, escapes: false } : rule };
      continue;
    }

    if (spec.shellVariables) {
      const variable = match(SHELL_VAR, line, pos);
      if (variable) {
        push(variable, "type");
        pos += variable.length;
        continue;
      }
    }

    const number = match(NUMBER, line, pos);
    if (number) {
      push(number, "number");
      pos += number.length;
      continue;
    }

    const ident = match(IDENT, line, pos);
    if (ident) {
      pos += ident.length;
      push(ident, classifyIdentifier(ident, line, pos, spec));
      continue;
    }

    push(line[pos] ?? "", "plain");
    pos += 1;
  }

  if (state.kind === "string" && !state.rule.multiline) state = CODE;
  return [tokens, state];
}

function classifyIdentifier(ident: string, line: string, end: number, spec: Spec): TokenKind {
  if (spec.keywords.has(ident)) return "keyword";
  if (spec.constants.has(ident)) return "number";
  const next = /^\s*(\S)/.exec(line.slice(end))?.[1];
  if (next === "(" || (spec.rust && line[end] === "!")) return "function";
  if (spec.capitalizedTypes && /^[A-Z]/.test(ident)) return "type";
  return "plain";
}

/** End of the block-comment text starting at `pos`, and the remaining depth. */
function scanBlock(line: string, pos: number, depth: number, spec: Spec): [number, number] {
  const [open, close] = spec.block ?? ["/*", "*/"];
  let i = pos;
  while (i < line.length) {
    if (line.startsWith(close, i)) {
      depth -= 1;
      i += close.length;
      if (depth === 0) return [i, 0];
    } else if (spec.nestedBlocks && line.startsWith(open, i)) {
      depth += 1;
      i += open.length;
    } else {
      i += 1;
    }
  }
  return [line.length, depth];
}

/** Index just after the closing delimiter, or -1 if the string continues. */
function scanString(line: string, pos: number, rule: StringRule): number {
  let i = pos;
  while (i < line.length) {
    if (rule.escapes && line[i] === "\\") {
      i += 2;
      continue;
    }
    if (line.startsWith(rule.close, i)) return i + rule.close.length;
    i += 1;
  }
  return -1;
}

function retag(tokens: Token[], kind: TokenKind) {
  // The JSON string just closed (possibly across earlier tokens) is an object key.
  for (let i = tokens.length - 1; i >= 0; i--) {
    const token = tokens[i];
    if (!token || token.kind !== "string") break;
    token.kind = kind;
  }
}
