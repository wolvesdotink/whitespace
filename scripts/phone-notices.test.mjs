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

test("a library declares the licences of its POM, or those of the POM it inherits from", () => {
  const cache = fs.mkdtempSync(join(tmpdir(), "poms-"));
  const library = (name, pom) => {
    const folder = join(cache, "org.example", name, "1.0");
    fs.mkdirSync(join(folder, "hash"), { recursive: true });
    fs.writeFileSync(join(folder, "hash", `${name}-1.0.pom`), `<project>${pom}</project>`);
    return folder;
  };
  const parent = (name) =>
    `<parent><groupId>org.example</groupId><artifactId>${name}</artifactId><version>1.0</version></parent>`;
  const licence = (name) => `<license><name>${name}</name></license>`;
  try {
    library("parent", licence("The Apache Software License, Version 2.0"));
    const child = library("child", `${parent("parent")}<!-- ${licence("GPL")} -->`);
    const both = library(
      "both",
      `${parent("parent")}${licence("The MIT License")}${licence("BSD")}`,
    );
    assert.deepEqual(declared(child), ["Apache-2.0"]);
    assert.deepEqual(declared(both), ["MIT", "BSD"]);
    assert.deepEqual(declared(library("none", "")), []);
    const names = ["Apache License 1.1", "Apache-2.0 AND GPL-2.0", "MIT AND GPL-2.0"];
    const all = `${[...names, "GPL OR MIT"].map(licence).join("")}<license></license>`;
    assert.deepEqual(declared(library("all", all)), [...names, "MIT", "a licence without a name"]);
  } finally {
    fs.rmSync(cache, { recursive: true });
  }
});
