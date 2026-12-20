import {
  type ApiError,
  ApiNetworkError,
  ApiProblem,
  ApiResponseError,
} from "@whitespace/api-client";
import { ADMIN_MESSAGES } from "@whitespace/i18n/admin";
import { createIntl } from "react-intl";
import openapi from "../../../../api/openapi.json";
import type { Format } from "../moderation/decision";
import {
  bodyOf,
  type Draft,
  parseStaffKey,
  questionOf,
  ROLES,
  rolesDiffer,
  type Sent,
  sentOf,
} from "../staff/enrol";

const intl = createIntl({ locale: "en", messages: ADMIN_MESSAGES.en });
const t: Format = (id, values) => intl.formatMessage({ id }, values);
const list = (items: string[]) => intl.formatList(items);

test("the form offers every role of the hub, each with its name and what it can do", () => {
  expect([...ROLES].sort()).toEqual([...openapi.components.schemas.Role.enum].sort());
  const missing = (["en", "de"] as const).flatMap((locale) => {
    const messages: Record<string, string | undefined> = ADMIN_MESSAGES[locale];
    return openapi.components.schemas.Role.enum
      .flatMap((role) => [`role.${role}`, `role_does.${role}`])
      .filter((id) => (messages[id] ?? "") === "")
      .map((id) => `${locale}: ${id}`);
  });
  expect(missing).toEqual([]);
});

/** A staff key's text: the tag 0x31 and 1952 bytes of the public key. */
const encoded = (tag: number) =>
  Buffer.concat([Buffer.from([tag]), Buffer.alloc(1952, 0xfb)]).toString("base64url");
const KEY = encoded(0x31);

test.each([
  ["a staff key's text", KEY, KEY],
  [
    "the text wrapped over lines and spaced, as a mail brings it",
    ` ${KEY.slice(0, 76)}\n${KEY.slice(76)} \n`,
    KEY,
  ],
  ["one character short", KEY.slice(1), null],
  ["one character more", `${KEY}A`, null],
  ["another tag", encoded(0x32), null],
  ["standard base64", Buffer.from(KEY, "base64url").toString("base64"), null],
  ["the staff id instead", "9a3e8d7b41c2a6e0f1d2c3b4a5965f0c", null],
  ["nothing", "", null],
])("a key's text of %s reads as the key or null", (_, text, expected) => {
  expect(parseStaffKey(text)).toBe(expected);
});

test.each<[string, Draft, ReturnType<typeof bodyOf>]>([
  [
    "a key and roles chosen out of order",
    { key: `${KEY}\n`, roles: ["auditor", "moderator"] },
    { ok: true, body: { key: KEY, roles: ["moderator", "auditor"] } },
  ],
  ["no role", { key: KEY, roles: [] }, { ok: false, errors: { roles: "enrol.error.roles" } }],
  [
    "nothing typed or chosen",
    { key: "", roles: [] },
    { ok: false, errors: { key: "enrol.error.key", roles: "enrol.error.roles" } },
  ],
])("a draft with %s gives its body or its errors", (_, draft, expected) => {
  expect(bodyOf(draft)).toEqual(expected);
});

test("the question names the roles, what each can do, from when, and how to take it back", () => {
  expect(questionOf(t, list, { key: KEY, roles: ["moderator", "auditor"] })).toBe(
    "Enrol this key with the roles Moderator and Auditor? " +
      "Moderator: Reviews reports and decides cases: sees the reported posts with their images and, on reports of illegal content, the reporter's name and email address, and can remove a post and take its media off the platform. Cannot manage staff, read the staff log, run the infrastructure or enter costs. " +
      "Auditor: Reads the staff log. Cannot change anything, moderate or manage staff. " +
      "The person who holds the key can act with these roles from their next request on. " +
      "To take it back, an owner revokes the member. This version of the admin app cannot revoke, so that needs another tool.",
  );
});

test.each([
  ["the same roles", ["moderator"], ["moderator"], false],
  ["the same roles in another order", ["moderator", "auditor"], ["auditor", "moderator"], false],
  ["a role fewer", ["moderator", "auditor"], ["moderator"], true],
  ["another role", ["moderator"], ["owner"], true],
] as const)("a member who holds %s is told apart or not", (_, sent, held, expected) => {
  expect(rolesDiffer(sent, held)).toBe(expected);
});

function problem(status: number, code: string | null, pointer: string | null = null): ApiProblem {
  const body = { type: "about:blank", title: null, detail: null, instance: null, pointer };
  return new ApiProblem(status, { ...body, block: null, objects: null, code }, {}, new Headers());
}

test.each<[string, ApiError, Sent]>([
  [
    "key_unavailable",
    problem(409, "key_unavailable"),
    { kind: "field", error: "enrol.error.key_unavailable" },
  ],
  [
    "malformed at the key",
    problem(400, "malformed", "/key"),
    { kind: "field", error: "enrol.error.key" },
  ],
  [
    "malformed without a pointer",
    problem(400, "malformed"),
    { kind: "refused", refusal: "refusal.other" },
  ],
  [
    "missing_permission",
    problem(403, "missing_permission"),
    { kind: "refused", refusal: "refusal.missing_permission" },
  ],
  ["not_staff", problem(401, "not_staff"), { kind: "refused", refusal: "refusal.not_staff" }],
  ["a server error with no code", problem(500, null), { kind: "lost" }],
  ["no answer", new ApiNetworkError(false), { kind: "lost" }],
  ["a gateway's page", new ApiResponseError(504, "not_a_problem", new Headers()), { kind: "lost" }],
])("the hub's %s has its meaning for the form", (_, error, expected) => {
  expect(sentOf(error)).toEqual(expected);
});
