// The problem codes the client knows by name, against the Rust sources
// that send them.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  commentProblemCodes,
  mediaProblemCodes,
  moderationProblemCodes,
  notificationProblemCodes,
  opsProblemCodes,
  postProblemCodes,
  staffProblemCodes,
  storyProblemCodes,
} from "../src/index";

const repo = join(__dirname, "..", "..", "..");

/** The codes of the `as_str` match of an error module, in its order. */
function codesOf(path: string): string[] {
  const source = readFileSync(join(repo, path), "utf8");
  const body = source.split("const fn as_str")[1]?.split("const fn")[0] ?? "";
  return [...body.matchAll(/=> "([a-z_]+)"/g)].map((match) => match[1] ?? "");
}

test.each([
  ["media", "crates/modules/media/src/error.rs", mediaProblemCodes],
  ["posts", "crates/modules/posts/src/error.rs", postProblemCodes],
  ["comments", "crates/modules/comments/src/error.rs", commentProblemCodes],
  ["stories", "crates/modules/stories/src/error.rs", storyProblemCodes],
] as const)("the %s codes are those of its module", (_, path, codes) => {
  const rust = codesOf(path);
  expect(rust.length).toBeGreaterThan(20);
  expect([...codes]).toEqual(rust);
});

test.each([
  ["staff", "crates/modules/staff/src/error.rs", staffProblemCodes],
  ["moderation", "crates/modules/moderation/src/error.rs", moderationProblemCodes],
  ["ops", "bins/ws-ops/src/lib.rs", opsProblemCodes],
  ["notifications", "crates/modules/notifications/src/error.rs", notificationProblemCodes],
] as const)("the %s codes are those of its module", (_, path, codes) => {
  const rust = codesOf(path);
  expect(rust.length).toBeGreaterThan(1);
  expect([...codes]).toEqual(rust);
});
