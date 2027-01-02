// Collects the licence texts of the free software that Whitespace ships.
//
//   node scripts/notices.mjs             writes the apps' notices
//   node scripts/notices.mjs --check     fails if they are out of date, or if
//                                        a crate of the hub has no text
//   node scripts/notices.mjs --hub DIR   writes the notices of the hub's
//                                        binaries into DIR
//
// Needs `pnpm install`, `cargo fetch --locked` and, for the apps, the Rust
// targets wasm32-unknown-unknown and wasm32-wasip1, and then no network. It reads what ships
// from what is built: the source maps of the apps' exports name every module,
// `cargo tree` every linked crate, and the toolchain the crates in its
// standard library.
//
// scripts/phone-notices.mjs does the same for the libraries that Gradle and
// CocoaPods bring into the phone builds.

import { execFileSync, spawn } from "node:child_process";
import * as fs from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

export const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const APP_NOTICES = join(root, "packages/ui/licenses/generated/notices.json");
const APPS = { mobile: ["web", "ios", "android"], admin: ["web"] };
const WEB = "wasm32-unknown-unknown";
/** Of the encoder of photos. */
const WEB_PHOTO = "wasm32-wasip1";
/** The crate that each Rust build of the apps starts from, by target. */
const CLIENT = {
  [WEB]: "ws-ffi",
  [WEB_PHOTO]: "ws-photo-web",
  "aarch64-apple-ios": "ws-native",
  "aarch64-linux-android": "ws-native",
};
const HUB = ["ws-api", "ws-worker", "ws-ops", "ws-rootkey", "ws-fetch", "ws-transcode"];
const HUB_TARGET = "x86_64-unknown-linux-gnu";

/**
 * The packages that come without a licence text, by the start of their name.
 * The standard text of the licence they declare stands in. Any other package
 * without a text is an error.
 */
const WITHOUT_TEXT =
  /^(@react-native\/|@ubjs\/|expo-router$|metro-runtime$|standard-navigation|libcrux-|openmls|hpke-rs|uniffi|jni$|qrcodegen$|wasip1$)/;

export const read = (path) => fs.readFileSync(path, "utf8");
const run = (command, args, options) =>
  execFileSync(command, args, { cwd: root, encoding: "utf8", maxBuffer: 2 ** 28, ...options });
const toolchain = (path) => join(run("rustc", ["--print", "sysroot"]).trim(), path);
const RUST_DOCS = "share/doc/rust";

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

const noticesOf = new Map();
/** The notices in the package folder `dir` and in every folder inside it. */
export function noticesUnder(dir) {
  if (!noticesOf.has(dir)) {
    const inside = fs
      .readdirSync(dir, { recursive: true, withFileTypes: true })
      .filter((entry) => entry.isDirectory())
      .map((entry) => join(entry.parentPath, entry.name))
      .filter((folder) => !relative(dir, folder).split("/").includes("node_modules"));
    noticesOf.set(dir, [dir, ...inside].sort().flatMap(noticesIn));
  }
  return noticesOf.get(dir);
}

/**
 * The npm package of the module `file`, with its notices. Of our own
 * packages, those in the folders from the module to the package's root.
 */
function npmPackage(file) {
  const above = [];
  for (let dir = dirname(file); dir !== root; dir = dirname(dir)) {
    above.push(...noticesIn(dir));
    const manifest = join(dir, "package.json");
    if (!fs.existsSync(manifest)) continue;
    const { name, version, license } = JSON.parse(read(manifest));
    if (!name || !version) continue;
    const own = !dir.includes("node_modules");
    return { name, version, license, dir, files: own ? above : noticesUnder(dir), own };
  }
  throw new Error(`${file} belongs to no package`);
}

/**
 * Throws unless the bundles for a phone hold the list of that phone's
 * libraries, and no other, and those for the web hold none.
 */
function checkPhoneLists(builds) {
  for (const platform of APPS.mobile) {
    const held = builds
      .filter((build) => build.platform === platform)
      .flatMap(({ sources }) => sources)
      .flatMap((source) => /licenses\/generated\/(ios|android)\.json$/.exec(source)?.[1] ?? []);
    const wanted = platform === "web" ? [] : [platform];
    if (String(held) !== String(wanted)) {
      throw new Error(`the app for ${platform} holds the lists of [${held}], not of [${wanted}]`);
    }
  }
}

/** Runs a command asynchronously and rejects on a non-zero exit. */
function runAsync(command, args, options) {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, { cwd: root, ...options });
    child.once("error", reject);
    child.once("exit", (code, signal) => {
      if (code === 0) resolve();
      else reject(new Error(`${command} ${args.join(" ")} exited with ${code ?? signal}`));
    });
  });
}

/** Upstream's texts for the libraries that come without theirs, by name or by Maven group. */
const KEPT = join(root, "packages/ui/licenses/libraries");

/** The folder with the texts kept for the library `name`, if there is one. */
export function kept(name) {
  // One engine for both phones.
  if (name === "com.facebook.hermes:hermes-android") return kept("hermes-engine");
  const [group] = name.split(":");
  const folders = [name.replace(":", "/"), group].map((folder) => join(KEPT, folder));
  return folders.find((folder) => fs.existsSync(join(folder, "LICENSE")));
}

/** A library that is known by its kept texts alone. Without them `grouped` refuses it. */
export const known = (name, version) => {
  const dir = kept(name);
  return { name, version, dir, files: dir && noticesUnder(dir) };
};

/** The encoder of photos in our own libraries, which no build tool knows. */
export const libaom = () => {
  const script = read(join(root, "crates/ws-native/libaom/build.sh"));
  return known("libaom", /^VERSION=(.+)$/m.exec(script)[1]);
};

/** The C library that Rust links into the encoder for the web. */
const wasiLibc = () => {
  const script = read(join(root, "packages/crypto/scripts/build-photo-wasm.sh"));
  return known("wasi-libc", `of WASI SDK ${/^SDK=(.+)$/m.exec(script)[1]}`);
};

/** The packages with modules in the bundles of the apps. */
async function bundled() {
  const out = fs.mkdtempSync(join(tmpdir(), "notices-"));
  try {
    // Export each app and platform concurrently with an isolated TMPDIR so
    // Metro caches do not collide across parallel workers.
    const jobs = Object.entries(APPS).flatMap(([app, platforms]) =>
      platforms.map((platform) => {
        const tmp = join(out, `tmp-${app}-${platform}`);
        fs.mkdirSync(tmp, { recursive: true });
        const args = [
          "exec",
          "expo",
          "export",
          "--source-maps",
          "--no-bytecode",
          "--platform",
          platform,
          "--output-dir",
          join(out, `${app}-${platform}`),
        ];
        return runAsync("pnpm", args, {
          cwd: join(root, "apps", app),
          env: {
            ...process.env,
            CI: "1",
            EXPO_NO_TELEMETRY: "1",
            EXPO_OFFLINE: "1",
            EXPO_PUBLIC_WEB_APP_URL: "http://localhost",
            TMPDIR: tmp,
          },
          stdio: ["ignore", "ignore", "inherit"],
        });
      }),
    );
    await Promise.all(jobs);
    const builds = fs.globSync("**/*.map", { cwd: out }).map((map) => ({
      platform: basename(dirname(map)),
      sources: JSON.parse(read(join(out, map))).sections.flatMap(({ map }) => map.sources),
    }));
    checkPhoneLists(builds);
    const modules = builds
      .flatMap(({ sources }) => sources)
      .filter((source) => /^\/(node_modules|packages|apps)\//.test(source));
    return [...new Set(modules)].map((module) => npmPackage(join(root, module)));
  } finally {
    fs.rmSync(out, { recursive: true });
  }
}

/**
 * The packages whose native code the phone builds link, which they also do
 * for one that no module imports. Those of development builds are among them.
 */
function autolinked() {
  const app = join(root, "apps/mobile");
  const list = (command, platform) => {
    // Not through pnpm, which can print a line of its own before the answer.
    const tool = join(app, "node_modules/.bin/expo-modules-autolinking");
    return JSON.parse(run(tool, [command, "--json", "--platform", platform], { cwd: app }));
  };
  const folders = ["ios", "android"].flatMap((platform) => [
    ...Object.values(list("search", platform)).map(({ path }) => path),
    ...Object.values(list("react-native-config", platform).dependencies).map(({ root }) => root),
  ]);
  return folders.map((folder) => npmPackage(join(folder, "package.json")));
}

/** Every crate the lock file names, by "name vX.Y.Z". */
function lockedCrates() {
  const args = ["metadata", "--format-version=1", "--locked", "--offline"];
  const { packages } = JSON.parse(run("cargo", args));
  return new Map(packages.map((crate) => [`${crate.name} v${crate.version}`, crate]));
}

/** The crates linked into the crates `names` for `target`. */
function linked(crates, names, target) {
  const args = ["tree", "--locked", "--offline", "--edges=normal,no-proc-macro", "--prefix=none"];
  args.push("--target", target, ...names.flatMap((name) => ["--package", name]));
  // Of the two modules for the web, the one of the messenger holds every crate of the other.
  if (names.includes("ws-ffi")) args.push("--features", "messenger");
  const lines = run("cargo", args).split("\n").filter(Boolean);
  return [...new Set(lines.map((line) => line.split(" ", 2).join(" ")))].map((id) => {
    const { name, version, license, manifest_path, source } = crates.get(id);
    const dir = dirname(manifest_path);
    return { name, version, license, dir, files: noticesUnder(dir), own: source === null };
  });
}

const plain = (html) =>
  html
    .replace(/<[^>]*>/g, "")
    .replace(/&#(\d+);/g, (_, code) => String.fromCodePoint(Number(code)))
    .replace(/\s*\n\s*\n\s*/g, "\n\n");

/** The Rust project's own list `file` of what is in the toolchain: its own sources, and the crates. */
function rustList(file) {
  const [, own, crates] = read(join(toolchain(RUST_DOCS), file)).split(
    /<h2 id="(?:longer-version|out-of-tree-dependencies)">.*<\/h2>/,
  );
  const others = crates.split("<h3>📦 ").slice(1);
  return {
    own: plain(own),
    crates: others.map((entry) => {
      const [, name, version] = /^(.+?)-(\d[^<]*)</.exec(entry);
      const [, license] = /<b>License:<\/b> ([^<]*)/.exec(entry);
      const texts = [...entry.matchAll(/<pre>(.*?)<\/pre>/gs)].map(([, text]) => plain(text));
      return { name, version, license, texts };
    }),
  };
}

/**
 * The standard library for `target`, and the crates inside it, by the
 * notices the Rust project publishes. Its list for the library leaves out
 * some of them, such as `object`: those come from the list for the whole
 * toolchain, which names each version of them it holds.
 */
function standardLibrary(target) {
  const inside = fs
    .readdirSync(toolchain(`lib/rustlib/${target}/lib`))
    .map((file) => /^lib(.+)-\w+\.rlib$/.exec(file)?.[1]);
  const { own, crates } = rustList("COPYRIGHT-library.html");
  const listed = new Set(crates.map(({ name }) => name));
  const more = rustList("COPYRIGHT.html").crates.filter(({ name }) => !listed.has(name));
  const licences = join(toolchain(RUST_DOCS), "licenses");
  const named = fs.readdirSync(licences).filter((file) => own.includes(basename(file, ".txt")));
  const text = [own, ...named.map((file) => read(join(licences, file)))].join("\n\n");
  const [, version] = run("rustc", ["--version"]).split(" ");
  return [
    { name: "Rust standard library", version, texts: [text] },
    ...[...crates, ...more].filter(({ name }) => inside.includes(name.replaceAll("-", "_"))),
  ];
}

/** What stands for the text that packages under `license` lack, if it is known here. */
export function standardText(license = "") {
  const about = `These packages come without a licence text. They declare ${license}.`;
  if (license === "MPL-2.0") {
    return `${about} Its text: https://mozilla.org/MPL/2.0/. Their source code, by name: https://crates.io or https://www.npmjs.com`;
  }
  if (license === "Android Software Development Kit License") {
    return `${about} Its text: https://developer.android.com/studio/terms.html`;
  }
  const id = ["MIT", "Apache-2.0"].find((known) => license.split(/[ ()/]+/).includes(known));
  if (!id) return undefined;
  const text = read(join(toolchain(RUST_DOCS), "licenses", `${id}.txt`));
  return `${about}\n\n${text.replace("<year> <copyright holders>", "their authors")}`;
}

/** The folders of a package whose texts are its own. An archive for Android has its code in classes.jar. */
export const OWN = /^(classes\.jar\/?)?(licen[cs]es|META-INF(\/.*)?)?$/i;

/**
 * One entry per licence text, with the packages under it. Texts that differ
 * in white space alone are one. A text inside a package, in a folder that is
 * not for licences (META-INF is, in a Java archive), covers what lies there:
 * it names the folder, and the package still needs a text of its own. The
 * order of `packages` does not matter. Throws for a package without a text.
 */
export function grouped(packages, textOf = read) {
  const groups = new Map();
  const missing = new Set();
  for (const { own, dir, files = [], texts = [], ...about } of packages) {
    const label = `${about.name} ${about.version}`;
    const found = texts.map((text) => [label, text]);
    for (const file of files) {
      const folder = relative(dir, dirname(file));
      // Of our own packages, only the folders with the work of others count.
      if (own) found.push([relative(root, dirname(file)), textOf(file)]);
      else if (OWN.test(folder)) found.push([label, textOf(file)]);
      else found.push([`${label} (${folder})`, textOf(file)]);
    }
    if (!own && !found.some(([name]) => name === label)) {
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

async function main([mode, dir]) {
  const crates = lockedCrates();
  const hub = () => grouped([...linked(crates, HUB, HUB_TARGET), ...standardLibrary(HUB_TARGET)]);
  if (mode === "--hub") {
    const text = hub().map((group) => `${group.packages.join("\n")}\n\n${group.text}\n`);
    return fs.writeFileSync(join(dir, "NOTICES.txt"), text.join(`\n${"=".repeat(80)}\n\n`));
  }
  const client = Object.entries(CLIENT).flatMap(([target, crate]) =>
    linked(crates, [crate], target),
  );
  const licence = read(join(root, "LICENSE")).trim();
  const { repository: source } = [...crates.values()].find(({ name }) => name === "ws-ffi");
  // The library for the web holds every crate that the ones for the phones hold.
  const notices = grouped([
    ...(await bundled()),
    ...autolinked(),
    ...client,
    ...standardLibrary(WEB),
    ...standardLibrary(WEB_PHOTO),
    libaom(),
    wasiLibc(),
  ]);
  const wanted = `${JSON.stringify({ source, licence, notices }, null, 1)}\n`;
  if (mode !== "--check") return fs.writeFileSync(APP_NOTICES, wanted);
  hub();
  if (wanted !== read(APP_NOTICES)) {
    throw new Error(`${relative(root, APP_NOTICES)} is out of date: run node scripts/notices.mjs`);
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).catch((error) => {
    console.error(error);
    process.exit(1);
  });
}
