// Collects the licence texts of the free software that Whitespace ships.
//
//   node scripts/notices.mjs             writes the apps' notices
//   node scripts/notices.mjs --check     fails if they are out of date, or if
//                                        a crate of the hub has no text
//   node scripts/notices.mjs --hub DIR   writes the notices of the hub's
//                                        binaries into DIR
//
// Needs `pnpm install` and `cargo fetch --locked`, and then no network. It
// reads what ships from what is built: the source maps of the apps' exports
// name every module, and `cargo tree` every linked crate.

import { execFileSync } from "node:child_process";
import * as fs from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const APP_NOTICES = join(root, "packages/ui/licenses/generated/notices.json");
const APPS = { mobile: ["web", "ios", "android"], admin: ["web"] };
const CLIENT_TARGETS = ["wasm32-unknown-unknown", "aarch64-apple-ios", "aarch64-linux-android"];
const HUB = ["ws-api", "ws-worker", "ws-ops", "ws-rootkey"];

/**
 * The packages that come without a licence text, by the start of their name.
 * The standard text of the licence they declare stands in. Any other package
 * without a text is an error.
 */
const WITHOUT_TEXT =
  /^(@react-native\/|expo-router$|metro-runtime$|standard-navigation|libcrux-|openmls|hpke-rs|Rust standard)/;

const read = (path) => fs.readFileSync(path, "utf8");
const run = (command, args, options) =>
  execFileSync(command, args, { cwd: root, encoding: "utf8", maxBuffer: 2 ** 28, ...options });
const rustDocs = () => join(run("rustc", ["--print", "sysroot"]).trim(), "share/doc/rust");

/** The files directly in `dir` that hold a licence or a notice. */
function noticesIn(dir) {
  const all = /^licenses$/i.test(basename(dir));
  const named = /^((un)?licen[cs]e|copying|copyright|notice|readme\.ijg)/i;
  return fs
    .readdirSync(dir, { withFileTypes: true })
    .filter((entry) => entry.isFile() && (all || named.test(entry.name)))
    .filter((entry) => !/\.(rs|[cm]?[jt]sx?|json|map|html)$/.test(entry.name))
    .map((entry) => join(dir, entry.name));
}

/** The npm package of the module `file`, with the notices in the folders from there to its root. */
function npmPackage(file) {
  const files = [];
  for (let dir = dirname(file); dir !== root; dir = dirname(dir)) {
    files.push(...noticesIn(dir));
    const manifest = join(dir, "package.json");
    if (!fs.existsSync(manifest)) continue;
    const { name, version, license } = JSON.parse(read(manifest));
    if (!name || !version) continue;
    return { name, version, license, files, own: !dir.includes("node_modules") };
  }
  throw new Error(`${file} belongs to no package`);
}

/** The packages with modules in the bundles of the apps. */
function bundled() {
  const out = fs.mkdtempSync(join(tmpdir(), "notices-"));
  try {
    for (const [app, platforms] of Object.entries(APPS)) {
      const only = platforms.flatMap((platform) => ["--platform", platform]);
      const args = ["exec", "expo", "export", "--source-maps", "--no-bytecode", ...only];
      run("pnpm", [...args, "--output-dir", join(out, app)], {
        cwd: join(root, "apps", app),
        env: { ...process.env, CI: "1", EXPO_NO_TELEMETRY: "1", EXPO_OFFLINE: "1" },
        stdio: ["ignore", "ignore", "inherit"],
      });
    }
    const modules = fs
      .globSync("**/*.map", { cwd: out })
      .flatMap((map) => JSON.parse(read(join(out, map))).sections)
      .flatMap((section) => section.map.sources)
      .filter((source) => /^\/(node_modules|packages|apps)\//.test(source));
    return [...new Set(modules)].map((module) => npmPackage(join(root, module)));
  } finally {
    fs.rmSync(out, { recursive: true });
  }
}

/** Every crate the lock file names, by "name vX.Y.Z". */
function lockedCrates() {
  const args = ["metadata", "--format-version=1", "--locked", "--offline"];
  const { packages } = JSON.parse(run("cargo", args));
  return new Map(packages.map((crate) => [`${crate.name} v${crate.version}`, crate]));
}

/** The crates linked into the crates `names` for `target`, or for this machine. */
function linked(crates, names, target) {
  const args = ["tree", "--locked", "--offline", "--edges=normal,no-proc-macro", "--prefix=none"];
  for (const name of names) args.push("--package", name);
  if (target) args.push("--target", target);
  const lines = run("cargo", args).split("\n").filter(Boolean);
  return [...new Set(lines.map((line) => line.split(" ", 2).join(" ")))].map((id) => {
    const { name, version, license, manifest_path, source } = crates.get(id);
    const dir = dirname(manifest_path);
    const inside = fs.readdirSync(dir, { recursive: true, withFileTypes: true });
    const folders = inside.filter((entry) => entry.isDirectory());
    const files = [dir, ...folders.map((entry) => join(entry.parentPath, entry.name))]
      .sort()
      .flatMap(noticesIn);
    return { name, version, license, files, own: source === null };
  });
}

/** What stands for the text that packages under `license` lack, if it is known here. */
function standardText(license = "") {
  const about = `These packages come without a licence text. They declare ${license}.`;
  if (license === "MPL-2.0") {
    return `${about} Its text: https://mozilla.org/MPL/2.0/. Their source code: https://crates.io`;
  }
  const id = ["MIT", "Apache-2.0"].find((known) => license.split(/[ ()/]+/).includes(known));
  if (!id) return undefined;
  const text = read(join(rustDocs(), "licenses", `${id}.txt`));
  return `${about}\n\n${text.replace("<year> <copyright holders>", "their authors")}`;
}

/**
 * One entry per licence text, with the packages under it. Texts that differ
 * in white space alone are one. The order of `packages` does not matter.
 * Throws for a package without a text.
 */
export function grouped(packages, textOf = read) {
  const groups = new Map();
  const missing = new Set();
  for (const { own, files, ...about } of packages) {
    const label = `${about.name} ${about.version}`;
    // Of our own packages, only the folders with the work of others count.
    const found = files.map((file) => [own ? relative(root, dirname(file)) : label, textOf(file)]);
    if (!own && files.length === 0) {
      const text = WITHOUT_TEXT.test(about.name) && standardText(about.license);
      if (text) found.push([label, text]);
      else missing.add(`${label} (${about.license})`);
    }
    for (const [name, text] of found) {
      const key = text.replace(/\s+/g, " ").trim();
      const group = groups.get(key) ?? { packages: new Set(), texts: [] };
      groups.set(key, group);
      group.packages.add(name);
      group.texts.push(text.trim());
    }
  }
  if (missing.size > 0) throw new Error(`no licence text: ${[...missing].join(", ")}`);
  return [...groups.values()]
    .map((group) => ({ packages: [...group.packages].sort(), text: group.texts.sort()[0] }))
    .sort((a, b) => (a.packages + a.text < b.packages + b.text ? -1 : 1));
}

function main([mode, dir]) {
  const crates = lockedCrates();
  const hub = () => grouped(linked(crates, HUB));
  if (mode === "--hub") {
    const text = hub().map((group) => `${group.packages.join("\n")}\n\n${group.text}\n`);
    fs.writeFileSync(join(dir, "NOTICES.txt"), text.join(`\n${"=".repeat(80)}\n\n`));
    const library = join(rustDocs(), "COPYRIGHT-library.html");
    return fs.copyFileSync(library, join(dir, "NOTICES-rust-library.html"));
  }
  const client = CLIENT_TARGETS.flatMap((target) => linked(crates, ["ws-ffi"], target));
  const [, version] = run("rustc", ["--version"]).split(" ");
  const rust = { name: "Rust standard library", version, license: "MIT", files: [] };
  const whitespace = { packages: ["Whitespace"], text: read(join(root, "LICENSE")).trim() };
  const notices = [whitespace, ...grouped([...bundled(), ...client, rust])];
  const { repository: source } = [...crates.values()].find(({ name }) => name === "ws-ffi");
  const wanted = `${JSON.stringify({ source, notices }, null, 1)}\n`;
  if (mode !== "--check") return fs.writeFileSync(APP_NOTICES, wanted);
  hub();
  if (wanted !== read(APP_NOTICES)) {
    throw new Error(`${relative(root, APP_NOTICES)} is out of date: run node scripts/notices.mjs`);
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main(process.argv.slice(2));
