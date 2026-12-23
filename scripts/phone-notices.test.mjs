import assert from "node:assert/strict";
import * as fs from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { declared, ios, pods } from "./phone-notices.mjs";

test("each pod appears once, with its version and where it is from", () => {
  const lock = `PODS:
  - glog (0.3.5):
    - ReactNativeDependencies
  - "RCT-Folly/Default (2024.11.18.00)":
    - ReactNativeDependencies
  - RCT-Folly/Fabric (2024.11.18.00)
  - Trunk (1.0.0)

DEPENDENCIES:
  - glog (from \`build/rndeps-facades/glog\`)

EXTERNAL SOURCES:
  glog:
    :path: build/rndeps-facades/glog
  RCT-Folly:
    :podspec: "../node_modules/react-native/RCT-Folly.podspec"

SPEC CHECKSUMS:
  glog: 02fdd9
`;
  assert.deepEqual(pods(lock), [
    { name: "glog", version: "0.3.5", from: "build/rndeps-facades/glog" },
    {
      name: "RCT-Folly",
      version: "2024.11.18.00",
      from: "../node_modules/react-native/RCT-Folly.podspec",
    },
    { name: "Trunk", version: "1.0.0", from: "" },
  ]);
});

test("an iPhone build has the pods whose code no npm package holds, each Swift package once", () => {
  const folder = fs.mkdtempSync(join(tmpdir(), "pods-"));
  const image = join(folder, "node_modules/image");
  const pod = ([name, path]) => `  ${name}:\n    :path: "${path}"`;
  const pods = Object.entries({
    "hermes-engine": "node_modules/react-native/sdks/hermes-engine/hermes-engine.podspec",
    glog: "node_modules/react-native/third-party-podspecs/glog.podspec",
    All: "node_modules/react-native/third-party-podspecs/ReactNativeDependencies.podspec",
    image: "node_modules/image",
    SDWebImage: "Trunk",
  });
  const lock = `PODS:\n${pods.map(([name]) => `  - ${name} (1)\n`).join("")}\n${pods.map(pod).join("\n")}`;
  const products = [{ spmPackages: [{ productName: "SDWebImage", version: { exact: "1" } }] }];
  fs.mkdirSync(image, { recursive: true });
  fs.writeFileSync(join(image, "spm.config.json"), JSON.stringify({ products }));
  fs.writeFileSync(join(folder, "Podfile.lock"), lock);
  const found = ios(join(folder, "Podfile.lock")).map(({ name }) => name);
  fs.rmSync(folder, { recursive: true });
  assert.deepEqual(found, ["hermes-engine", "glog", "SDWebImage"]);
});

test("a library declares the licences of its POM, each as exactly what it is", () => {
  const licence = (name) => `<license>\n<name> ${name}\n</name></license>`;
  const names = ["Apache License 1.1", "Apache-2.0 AND GPL-2.0", "MIT AND GPL-2.0", "BSD"];
  const all = [...names, "GPL OR MIT", "The Apache License, Version 2.0"].map(licence).join("");
  const pom = `<name>Library</name><!-- ${licence("Old")} --><licenses>${all}<license></license></licenses>`;
  const others = ["MIT", "Apache-2.0", "a licence without a name"];
  assert.deepEqual(declared(pom), [...names, ...others]);
  assert.deepEqual(declared("<name>Library</name>"), []);
});
