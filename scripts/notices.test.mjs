import assert from "node:assert/strict";
import { test } from "node:test";
import { grouped } from "./notices.mjs";

const shipped = (name, files, more) => {
  return { name, version: "1.0.0", license: "MIT", dir: name, files, ...more };
};

test("a licence text appears once, with every package under it, in any order", () => {
  const texts = { "a/LICENSE": "MIT\n  text\n", "b/LICENSE": "MIT text", "b/NOTICE": "By b." };
  const packages = [
    shipped("b", ["b/LICENSE", "b/NOTICE"]),
    shipped("a", ["a/LICENSE"]),
    shipped("b", ["b/NOTICE"]),
    shipped("ours", [], { own: true }),
  ];
  for (const order of [packages, packages.toReversed()]) {
    assert.deepEqual(
      grouped(order, (file) => texts[file]),
      [
        { packages: ["a 1.0.0", "b 1.0.0"], text: "MIT\n  text" },
        { packages: ["b 1.0.0"], text: "By b." },
      ],
    );
  }
});

test("a text in a folder inside a package names the folder, and stands for no text of the package", () => {
  const packages = [shipped("b", ["b/licenses/MIT", "b/vendor/x/LICENSE"])];
  assert.deepEqual(
    grouped(packages, (file) => file).flatMap((notice) => notice.packages),
    ["b 1.0.0 (vendor/x)", "b 1.0.0"],
  );
  assert.throws(() => grouped([shipped("a", ["a/vendor/x/LICENSE"])], (file) => file), /a 1\.0\.0/);
});

test("a package without a licence text that nobody listed fails by name", () => {
  assert.throws(() => grouped([shipped("new", [])]), /no licence text: new 1\.0\.0 \(MIT\)/);
});
