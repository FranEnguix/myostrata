#!/usr/bin/env node
// Verifies that every version declaration agrees and is valid SemVer.
// Usage: node scripts/check-version.mjs [vX.Y.Z]
// With a tag argument (release builds), the tag must match the version and
// CHANGELOG.md must contain a section for it.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (path) => readFileSync(join(root, path), "utf8");

const SEMVER =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*)(?:\.(?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*))*))?(?:\+([0-9a-zA-Z-]+(?:\.[0-9a-zA-Z-]+)*))?$/;

function cargoPackageVersion(toml) {
  const section = toml.split(/^\[/m).find((part) => part.startsWith("package]"));
  const match = section?.match(/^version\s*=\s*"([^"]+)"/m);
  return match?.[1];
}

function cargoLockVersion(lock) {
  const match = lock.match(/\[\[package\]\]\s*\nname = "myostrata"\s*\nversion = "([^"]+)"/);
  return match?.[1];
}

const sources = {
  "package.json": JSON.parse(read("package.json")).version,
  "package-lock.json": JSON.parse(read("package-lock.json")).version,
  "src-tauri/tauri.conf.json": JSON.parse(read("src-tauri/tauri.conf.json")).version,
  "src-tauri/Cargo.toml": cargoPackageVersion(read("src-tauri/Cargo.toml")),
  "src-tauri/Cargo.lock": cargoLockVersion(read("src-tauri/Cargo.lock")),
};

const errors = [];
const version = sources["package.json"];
for (const [file, value] of Object.entries(sources)) {
  if (!value) errors.push(`${file}: no version found`);
  else if (value !== version) errors.push(`${file}: ${value} does not match package.json ${version}`);
}
if (version && !SEMVER.test(version)) errors.push(`${version} is not a valid SemVer version`);

const tag = process.argv[2];
if (tag) {
  if (tag !== `v${version}`) errors.push(`tag ${tag} does not match version v${version}`);
  const changelog = read("CHANGELOG.md");
  if (!changelog.includes(`## [${version}]`)) errors.push(`CHANGELOG.md has no "## [${version}]" section`);
}

if (errors.length > 0) {
  for (const error of errors) console.error(`version check: ${error}`);
  process.exit(1);
}
console.log(`version check: ${version} is consistent${tag ? ` with ${tag}` : ""}`);
