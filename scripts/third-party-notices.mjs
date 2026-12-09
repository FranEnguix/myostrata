// Writes THIRD_PARTY_NOTICES.md: every third-party package that release builds
// include, with its license and the license and notice files it publishes.
//
// Rust crates are those Cargo.lock resolves as normal (not build or dev)
// dependencies for the release targets; JavaScript packages are the
// non-development entries of package-lock.json; fonts are the files in
// public/fonts, described in FONTS below. Identical texts are printed
// once, with every package that ships them.
//
// Usage: node scripts/third-party-notices.mjs [--check]
//   --check  exits with an error when the file is out of date.
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const output = join(root, "THIRD_PARTY_NOTICES.md");
const TARGETS = ["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-apple-darwin", "x86_64-apple-darwin"];
const LICENSE_FILE = /^(licen[cs]e|copying|notice|copyright|unlicense|authors)([-._ ].*)?$/i;

/** License and notice files a package publishes, by relative name. */
function licenseFiles(dir) {
  const found = new Map();
  const add = (name, path) => {
    if (statSync(path).isFile()) found.set(name, readFileSync(path, "utf8").replace(/\r\n?/g, "\n").trim());
  };
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (LICENSE_FILE.test(name)) add(name, path);
    else if (/^licen[cs]es$/i.test(name) && statSync(path).isDirectory()) {
      for (const inner of readdirSync(path)) add(`${name}/${inner}`, join(path, inner));
    }
  }
  return [...found.entries()].sort(([a], [b]) => a.localeCompare(b));
}

function rustPackages() {
  const args = [
    "metadata",
    "--format-version",
    "1",
    "--locked",
    "--manifest-path",
    join(root, "src-tauri", "Cargo.toml"),
  ];
  for (const target of TARGETS) args.push("--filter-platform", target);
  const meta = JSON.parse(execFileSync("cargo", args, { maxBuffer: 512 * 1024 * 1024, encoding: "utf8" }));
  const nodes = new Map(meta.resolve.nodes.map((node) => [node.id, node]));
  const shipped = new Set();
  const stack = [meta.resolve.root];
  while (stack.length > 0) {
    const id = stack.pop();
    if (shipped.has(id)) continue;
    shipped.add(id);
    for (const dep of nodes.get(id).deps) {
      if (dep.dep_kinds.some((kind) => kind.kind === null)) stack.push(dep.pkg);
    }
  }
  shipped.delete(meta.resolve.root);
  return meta.packages
    .filter((pkg) => shipped.has(pkg.id))
    .map((pkg) => ({
      name: pkg.name,
      version: pkg.version,
      license: pkg.license ?? "see its license file",
      source: pkg.repository ?? `https://crates.io/crates/${pkg.name}`,
      files: licenseFiles(dirname(pkg.manifest_path)),
    }));
}

function javascriptPackages() {
  const lock = JSON.parse(readFileSync(join(root, "package-lock.json"), "utf8"));
  return Object.entries(lock.packages)
    .filter(([path, entry]) => path.startsWith("node_modules/") && !entry.dev)
    .map(([path, entry]) => {
      const name = path.slice(path.lastIndexOf("node_modules/") + "node_modules/".length);
      const dir = join(root, path);
      const manifest = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
      const repository = typeof manifest.repository === "string" ? manifest.repository : manifest.repository?.url;
      return {
        name,
        version: entry.version,
        license: entry.license ?? manifest.license ?? "see its license file",
        source: repository?.replace(/^git\+/, "") ?? `https://www.npmjs.com/package/${name}`,
        files: existsSync(dir) ? licenseFiles(dir) : [],
      };
    });
}

/** Fonts bundled in public/fonts, with the release they were taken from. */
const FONTS = [
  { name: "IBM Plex Mono", version: "2.5.0", license: "OFL-1.1", source: "https://github.com/IBM/plex" },
  { name: "IBM Plex Sans", version: "1.3.6", license: "OFL-1.1", source: "https://github.com/IBM/plex" },
];

function fontPackages() {
  const license = readFileSync(join(root, "public", "fonts", "LICENSE.txt"), "utf8").replace(/\r\n?/g, "\n").trim();
  return FONTS.map((font) => ({ ...font, files: [["LICENSE.txt", license]] }));
}

const byName = (a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version, "en", { numeric: true });

function table(packages) {
  const rows = packages.map((pkg) => `| ${pkg.name} | ${pkg.version} | ${pkg.license} | ${pkg.source} |`);
  return ["| Package | Version | License | Source |", "|---|---|---|---|", ...rows].join("\n");
}

function render() {
  const rust = rustPackages().sort(byName);
  const javascript = javascriptPackages().sort(byName);
  const fonts = fontPackages().sort(byName);
  const texts = new Map();
  const without = [];
  for (const pkg of [...rust, ...javascript, ...fonts]) {
    if (pkg.files.length === 0) without.push(pkg);
    for (const [, text] of pkg.files) {
      const users = texts.get(text) ?? [];
      users.push(`${pkg.name} ${pkg.version}`);
      texts.set(text, users);
    }
  }
  const sections = [...texts.entries()]
    .map(([text, users]) => ({ text, users: [...new Set(users)] }))
    .sort((a, b) => a.users[0].localeCompare(b.users[0]) || a.text.localeCompare(b.text));
  const fence = (text) => {
    let marks = "```";
    while (text.includes(marks)) marks += "`";
    return `${marks}text\n${text}\n${marks}`;
  };
  return [
    "# Third-party notices",
    "",
    "Myostrata release builds include the third-party software listed here. Each package is used under the license shown; where a package offers a choice of licenses, Myostrata may use any of them. Their source code is available where the Source column points.",
    "",
    "This file is generated by `npm run notices` from `Cargo.lock`, `package-lock.json` and the fonts in `public/fonts`. Do not edit it by hand.",
    "",
    `## Rust crates (${rust.length})`,
    "",
    table(rust),
    "",
    `## JavaScript packages (${javascript.length})`,
    "",
    table(javascript),
    "",
    `## Fonts (${fonts.length})`,
    "",
    table(fonts),
    "",
    "## License and notice texts",
    "",
    "Each text below is reproduced as the packages that use it publish it.",
    "",
    ...sections.flatMap(({ text, users }) => [`### ${users.join(", ")}`, "", fence(text), ""]),
    "## Packages that publish no license file",
    "",
    "These packages state their license only in their metadata. The license texts are the standard ones for the licenses named.",
    "",
    ...without.map((pkg) => `- ${pkg.name} ${pkg.version}: ${pkg.license}`),
    "",
  ].join("\n");
}

const text = render();
if (process.argv.includes("--check")) {
  const current = existsSync(output) ? readFileSync(output, "utf8") : "";
  if (current !== text) {
    console.error("THIRD_PARTY_NOTICES.md is out of date. Run `npm run notices`.");
    process.exit(1);
  }
} else {
  writeFileSync(output, text);
  console.log(`Wrote ${output} (${Math.round(text.length / 1024)} KiB).`);
}
