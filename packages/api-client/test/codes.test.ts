// The problem codes the client knows by name, against the Rust sources
// that send them.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  collaborationProblemCodes,
  commentProblemCodes,
  costProblemCodes,
  mediaProblemCodes,
  messagingProblemCodes,
  moderationProblemCodes,
  notificationProblemCodes,
  opsActionProblemCodes,
  opsProblemCodes,
  opsReadProblemCodes,
  organisationProblemCodes,
  paymentProblemCodes,
  postProblemCodes,
  projectProblemCodes,
  staffProblemCodes,
  storyProblemCodes,
} from "../src/index";

const repo = join(__dirname, "..", "..", "..");

/**
 * The codes of the match in the function `name` of an error module, in its
 * order: the first such function, or the first after `after`.
 */
function codesOf(path: string, after = "", name = "as_str"): string[] {
  const text = readFileSync(join(repo, path), "utf8");
  const source = text.slice(text.indexOf(after));
  const body = source.split(`fn ${name}`)[1]?.split("fn ")[0] ?? "";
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
  ["ops", "bins/ws-ops/src/problems.rs", opsProblemCodes],
  ["notifications", "crates/modules/notifications/src/error.rs", notificationProblemCodes],
  ["organisations", "crates/modules/organisations/src/error.rs", organisationProblemCodes],
  ["projects", "crates/modules/projects/src/error.rs", projectProblemCodes],
  ["payments", "crates/modules/payments/src/error.rs", paymentProblemCodes],
  ["costs", "crates/modules/costs/src/error.rs", costProblemCodes],
] as const)("the %s codes are those of its module", (_, path, codes) => {
  const rust = codesOf(path);
  expect(rust.length).toBeGreaterThan(1);
  expect([...codes]).toEqual(rust);
});

test.each([
  ["ActionCode", opsActionProblemCodes],
  ["ReadCode", opsReadProblemCodes],
] as const)("the codes of the operations service's %s are those of the enum", (name, codes) => {
  const rust = codesOf("bins/ws-ops/src/problems.rs", `impl ${name}`);
  expect(rust.length).toBeGreaterThan(1);
  expect([...codes]).toEqual(rust);
});

test("the collaborations codes are those of its module and of a signature under the terms", () => {
  const own = codesOf("crates/modules/collaborations/src/error.rs");
  expect(own.length).toBeGreaterThan(1);
  expect(collaborationProblemCodes.slice(0, own.length)).toEqual(own);
  const signature = codesOf("crates/ws-protocol/src/error.rs", "impl Error", "code");
  const rest = collaborationProblemCodes.slice(own.length);
  expect(signature.filter((code) => rest.some((known) => known === code))).toEqual(rest);
});

test("the messaging codes are those of its module, of ws-mls and of a certificate", () => {
  const own = codesOf("crates/modules/messaging/src/error.rs");
  const mls = codesOf("crates/ws-mls/src/hub_group.rs", "impl HubError", "code");
  expect(mls.length).toBeGreaterThan(1);
  const known = [...new Set([...own, ...mls])];
  expect(messagingProblemCodes.slice(0, known.length)).toEqual(known);
  const certificate = codesOf("crates/ws-protocol/src/error.rs", "impl Error", "code");
  const rest = messagingProblemCodes.slice(known.length);
  expect(certificate.filter((code) => rest.some((known) => known === code))).toEqual(rest);
});
