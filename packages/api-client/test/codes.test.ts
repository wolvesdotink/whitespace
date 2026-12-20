// The problem codes the client knows by name, against the Rust sources
// that send them.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  commentProblemCodes,
  mediaProblemCodes,
  postProblemCodes,
  staffProblemCodes,
} from "../src/index";

const repo = join(__dirname, "..", "..", "..");

/** The codes of the `as_str` match of an error module, in its order. */
function codesOf(path: string): string[] {
  const source = readFileSync(join(repo, path), "utf8");
  const body = source.split("pub const fn as_str")[1]?.split("pub const fn")[0] ?? "";
  return [...body.matchAll(/=> "([a-z_]+)"/g)].map((match) => match[1] ?? "");
}

test("the media codes are those of the media module", () => {
  const rust = codesOf("crates/modules/media/src/error.rs");
  expect(rust.length).toBeGreaterThan(30);
  expect([...mediaProblemCodes]).toEqual(rust);
});

test("the post codes are those of the posts module", () => {
  const rust = codesOf("crates/modules/posts/src/error.rs");
  expect(rust.length).toBeGreaterThan(20);
  expect([...postProblemCodes]).toEqual(rust);
});

test("the comment codes are those of the comments module", () => {
  const rust = codesOf("crates/modules/comments/src/error.rs");
  expect(rust.length).toBeGreaterThan(20);
  expect([...commentProblemCodes]).toEqual(rust);
});

test("the staff codes are those of the staff module", () => {
  const rust = codesOf("crates/modules/staff/src/error.rs");
  expect(rust.length).toBeGreaterThan(4);
  expect([...staffProblemCodes]).toEqual(rust);
});
