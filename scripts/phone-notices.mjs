// Collects the licence texts of the libraries that Gradle and CocoaPods bring
// into the phone builds, for the page "Free software" of the phone app.
//
//   node scripts/phone-notices.mjs ios apps/mobile/ios/Podfile.lock
//   node scripts/phone-notices.mjs android \
//     apps/mobile/android/app/build/release-libraries.txt
//
// writes packages/ui/licenses/generated/<platform>.json, prints the libraries
// and fails if that changed the file. Only a build knows what it links, so
// ios.yml and android.yml run this, after `pod install` and after the task of
// apps/mobile/scripts/libraries.gradle. It needs no network.
//
// What an npm package brings itself is in notices.json (scripts/notices.mjs).
// A library that is compiled into another one can lack here: no list names
// it. packages/ui/licenses/libraries has a folder for each one we know.

import { spawnSync } from "node:child_process";
import * as fs from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { grouped, noticesUnder, OWN, read, root, standardText } from "./notices.mjs";

const LICENSES = join(root, "packages/ui/licenses");
/** Upstream's texts for the libraries that come without theirs, by name or by Maven group. */
const KEPT = join(LICENSES, "libraries");

/** The pods whose code is ours, or that of an npm package. */
const NPM = /(^|\/)node_modules\/|^\.\.\/modules\/|^build\/(rncore-facades|generated)\//;
/** Pods whose code React Native fetches. ReactNativeDependencies only bundles others of the list. */
const FETCHED = /\/react-native\/(sdks|third-party-podspecs\/(?!ReactNativeDependencies\.))/;

/**
 * The libraries inside React Native's own library for Android, which only its
 * version catalogue names: the key there, and the name of the pod.
 */
const IN_REACT_ANDROID = {
  boost: "boost",
  doubleconversion: "DoubleConversion",
  fastFloat: "fast_float",
  fmt: "fmt",
  folly: "RCT-Folly",
  glog: "glog",
};

/** The folder with the texts kept for the library `name`, if there is one. */
function kept(name) {
  // One engine for both phones.
  if (name === "com.facebook.hermes:hermes-android") return kept("hermes-engine");
  const [group] = name.split(":");
  const folders = [name.replace(":", "/"), group].map((folder) => join(KEPT, folder));
  return folders.find((folder) => fs.existsSync(join(folder, "LICENSE")));
}

/** A library that is known by its kept texts alone. Without them `grouped` refuses it. */
const known = (name, version) => {
  const dir = kept(name);
  return { name, version, dir, files: dir && noticesUnder(dir) };
};

/** Each pod that the `Podfile.lock` with the text `lock` installs, and where it is from. */
export function pods(lock) {
  const [installed] = lock.split("\n\n", 1);
  const places = lock.matchAll(/^ {2}"?([^\s":]+)"?:\n {4}:(?:path|podspec): "?([^"\n]+)/gm);
  const from = new Map([...places].map(([, name, place]) => [name, place]));
  const names = installed.matchAll(/^ {2}- "?([^\s"/]+)[^\s"]* \(([^)]+)\)/gm);
  const versions = new Map([...names].map(([, name, version]) => [name, version]));
  return [...versions].map(([name, version]) => ({ name, version, from: from.get(name) ?? "" }));
}

/**
 * The libraries of an iPhone build: the pods from elsewhere than npm, and the
 * Swift packages that Expo's precompiled modules hold and that are no pods.
 */
export function ios(lock) {
  const all = pods(read(lock));
  const modules = all.flatMap(
    ({ from }) => /^.*node_modules\/(@[^/]+\/)?[^/]+/.exec(from)?.[0] ?? [],
  );
  const swift = [...new Set(modules)]
    .map((folder) => join(dirname(lock), folder, "spm.config.json"))
    .filter((config) => fs.existsSync(config))
    .flatMap((config) => JSON.parse(read(config)).products)
    .flatMap((product) => product.spmPackages ?? [])
    .filter(({ productName }) => !all.some(({ name }) => name === productName))
    .map(({ productName, version }) => known(productName, version.exact));
  const others = all.filter(({ from }) => FETCHED.test(from) || !NPM.test(from));
  return [...others.map(({ name, version }) => known(name, version)), ...swift];
}

const APACHE = /^(the )?apache([ -](software )?licen[cs]e)?,?[ -](version )?2(\.0)?$/i;
const MIT = /^(the )?mit( licen[cs]e)?$/i;
/** What a POM can declare that has a standard text. */
const STANDARD = ["Apache-2.0", "MIT", "Android Software Development Kit License"];

/**
 * The licence that a POM calls `name`: "Apache-2.0" or "MIT" if it is exactly
 * that or leaves the choice, else the name itself, which has no standard text.
 */
function licence(name = "a licence without a name") {
  const plain = name.replace(/\s+/g, " ");
  const choices = /[()]/.test(plain) ? [plain] : plain.split(/ or /i);
  if (choices.some((choice) => APACHE.test(choice))) return "Apache-2.0";
  return choices.some((choice) => MIT.test(choice)) ? "MIT" : plain;
}

/**
 * The licences that a library declares in its POM, or in the one that it
 * inherits from. `folder` is the library's version in Gradle's cache.
 */
export function declared(folder) {
  const [file] = fs.globSync("*/*.pom", { cwd: folder });
  if (!file) return [];
  const pom = read(join(folder, file)).replace(/<!--.*?-->/gs, "");
  const value = (tag, text) => new RegExp(`<${tag}>\\s*(.*?)\\s*</${tag}>`, "s").exec(text)?.[1];
  const names = [...pom.matchAll(/<license>.*?<\/license>/gs)].map(([text]) => value("name", text));
  if (names.length > 0) return names.map(licence);
  const parent = value("parent", pom);
  if (!parent) return [];
  const place = ["groupId", "artifactId", "version"].map((tag) => value(tag, parent));
  return declared(join(folder, "../../..", ...place));
}

/** Unpacks into `dir` the texts of an archive for Android or Java. Jars inside it become folders. */
function unpack(archive, dir) {
  const texts = ["licen[cs]e", "copying", "copyright", "notice", "readme.ijg"].map((t) => `*${t}*`);
  const jars = ["classes.jar", "libs/*.jar"];
  const args = ["-qqoC", archive, ...jars, ...texts, "-x", "*.class", "-d", dir];
  const { status } = spawnSync("unzip", args);
  // 1: the archive is empty. 11: it holds none of them.
  if (![0, 1, 11].includes(status)) throw new Error(`unzip cannot read ${archive}`);
  for (const jar of jars.flatMap((name) => fs.globSync(name, { cwd: dir }))) {
    const folder = join(dir, jar);
    fs.renameSync(folder, `${folder}.zip`);
    unpack(`${folder}.zip`, folder);
    fs.rmSync(`${folder}.zip`);
  }
}

/** The texts that Google's libraries bring for the code inside them, each with its name. */
function inGoogles(dir) {
  const index = join(dir, "third_party_licenses.json");
  if (!fs.existsSync(index)) return [];
  const all = fs.readFileSync(join(dir, "third_party_licenses.txt"));
  const parts = Object.entries(JSON.parse(read(index)));
  return parts.map(([part, { start, length }]) => [part, `${all.subarray(start, start + length)}`]);
}

/** The libraries of an Android build, from the list that libraries.gradle writes. */
function android(list) {
  const out = fs.mkdtempSync(join(tmpdir(), "notices-"));
  try {
    const archives = read(list)
      .trim()
      .split("\n")
      .map((line) => line.split("\t"));
    const libraries = archives
      .filter(([, file]) => !file.includes("node_modules"))
      .flatMap(([id, file]) => {
        const [, name, version] = /^(.+):([^:]+)$/.exec(id);
        if (kept(name)) return known(name, version);
        // Gradle can list a library twice.
        const dir = fs.mkdtempSync(join(out, "library-"));
        unpack(file, dir);
        const files = noticesUnder(dir);
        const licences = declared(dirname(dirname(file)));
        const standard = licences.map((l) => (STANDARD.includes(l) ? standardText(l) : undefined));
        const own = files
          .filter((text) => OWN.test(relative(dir, dirname(text))))
          .some((text) => /licen[cs]e|copying/i.test(basename(text)));
        // A notice alone is no licence text: without one, `grouped` names the library.
        const bare = !own && (standard.length === 0 || standard.includes(undefined));
        const texts = own || bare ? [] : standard;
        const parts = inGoogles(dir).map(([part, text]) => {
          return { name, version: `${version} (${part})`, texts: [text] };
        });
        return [
          { name, version, license: licences.join(", "), dir, files: bare ? [] : files, texts },
          ...parts,
        ];
      });
    const catalogue = read(
      join(root, "apps/mobile/node_modules/react-native/gradle/libs.versions.toml"),
    );
    const inside = Object.entries(IN_REACT_ANDROID).map(([key, name]) => {
      const [, version] = new RegExp(`^${key} *= *"(.+)"`, "m").exec(catalogue);
      return known(name, version.replaceAll("_", "."));
    });
    return grouped([...libraries, ...inside]);
  } finally {
    fs.rmSync(out, { recursive: true });
  }
}

function main([platform, list]) {
  const notices = platform === "ios" ? grouped(ios(list)) : android(list);
  const file = join(LICENSES, `generated/${platform}.json`);
  const before = fs.existsSync(file) && read(file);
  const wanted = `${JSON.stringify(notices, null, 1)}\n`;
  fs.writeFileSync(file, wanted);
  console.log([...new Set(notices.flatMap(({ packages }) => packages))].sort().join("\n"));
  if (wanted !== before)
    throw new Error(`${relative(root, file)} was out of date: commit the new one`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main(process.argv.slice(2));
