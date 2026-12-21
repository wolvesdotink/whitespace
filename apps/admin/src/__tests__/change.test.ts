import {
  type ApiError,
  ApiNetworkError,
  ApiProblem,
  ApiResponseError,
} from "@whitespace/api-client";
import type { StaffRole } from "@whitespace/crypto";
import { ADMIN_MESSAGES, type AdminMessageId } from "@whitespace/i18n/admin";
import { createIntl } from "react-intl";
import type { Format } from "../moderation/decision";
import {
  afterOf,
  type Change,
  type Checked,
  checkedOf,
  type KeyToRevoke,
  keyLine,
  questionOf,
  rolesChange,
  type Sent,
  sentOf,
  unavailableOf,
} from "../staff/change";
import { ROLES } from "../staff/enrol";

const intl = createIntl({ locale: "en", messages: ADMIN_MESSAGES.en, timeZone: "UTC" });
const t: Format = (id, values) => intl.formatMessage({ id }, values);
const ID = "9a3e8d7b41c2a6e0f1d2c3b4a5965f0c";
const ME = "5f0c9a3e8d7b41c2a6e0f1d2c3b4a596";

const AUDITOR = "Auditor: Reads the staff log. Cannot change anything, moderate or manage staff.";
const NEXT = "The change holds from their next request on.";

test.each<[string, StaffRole[], StaffRole[], boolean, string | null]>([
  ["the same roles", ["moderator", "auditor"], ["auditor", "moderator"], false, null],
  [
    "a role gained",
    ["moderator"],
    ["auditor", "moderator"],
    false,
    `Change the roles of ${ID}? They gain Auditor. ${AUDITOR} ${NEXT}`,
  ],
  [
    "a role gained and two lost",
    ["owner", "moderator"],
    ["auditor"],
    false,
    `Change the roles of ${ID}? They gain Auditor. ${AUDITOR} They lose Owner and Moderator. ${NEXT}`,
  ],
  [
    "every role lost",
    ["moderator"],
    [],
    false,
    `Change the roles of ${ID}? They lose Moderator. ${t("change.no_role")} ${NEXT}`,
  ],
  [
    "their own owner role lost",
    ["owner"],
    ["moderator"],
    true,
    `Change the roles of ${ID}? They gain Moderator. Moderator: ${t("role_does.moderator")} They lose Owner. ${NEXT} ${t("change.self_owner")}`,
  ],
  [
    "a role of their own lost, the owner role kept",
    ["owner", "auditor"],
    ["owner"],
    true,
    `Change the roles of ${ID}? They lose Auditor. ${NEXT}`,
  ],
])(
  "a change from %s sends the roles in the hub's order and asks what changes",
  (_, held, chosen, self, expected) => {
    const change = rolesChange(ID, held, chosen);
    if (expected === null) return expect(change).toBeNull();
    expect(change).toMatchObject({
      kind: "roles",
      staff: ID,
      roles: ROLES.filter((role) => chosen.includes(role)),
    });
    expect(change && questionOf(t, intl, change, self)).toBe(expected);
  },
);

const KEY = "3f2a9c1b".padEnd(64, "0");
const OTHER_KEY = "77".padEnd(64, "1");
const key = (key_id: string, revoked_at: number | null = null) => ({
  key_id,
  enrolled_at: 1767225600,
  revoked_at,
});
const holder = (roles: StaffRole[], keys: ReturnType<typeof key>[]) => ({
  staff: ID,
  roles,
  enrolled_at: 2,
  revoked_at: null,
  keys,
});
const revokeKey: Change = {
  kind: "revoke_key",
  staff: ID,
  keyId: KEY,
  added: 1767225600,
  last: false,
  owner: false,
  own: false,
};
const REVOKE_KEY = `Revoke key 3f2a9c1b, added Jan 1, 2026, 12:00 AM, of ${ID}? ${t("keys.revoke_facts")}`;
const ADD_KEY = `Add this key to ${ID}? ${t("keys.add_facts")}`;
test.each<[string, Change, boolean, string]>([
  [
    "another member",
    { kind: "revoke", staff: ID },
    false,
    `Revoke ${ID}? ${t("change.revoke_facts")}`,
  ],
  [
    "the owner themselves",
    { kind: "revoke", staff: ID },
    true,
    `Revoke ${ID}? ${t("change.revoke_facts")} ${t("change.revoke_self")}`,
  ],
  ["a key of a member with another key", revokeKey, false, REVOKE_KEY],
  [
    "a member's last key",
    { ...revokeKey, last: true },
    false,
    `${REVOKE_KEY} ${t("keys.revoke_last")}`,
  ],
  [
    "an owner's last key, which this device signs with",
    { ...revokeKey, last: true, owner: true, own: true },
    true,
    `${REVOKE_KEY} ${t("keys.revoke_last")} ${t("keys.revoke_last_owner")} ${t("keys.revoke_own")}`,
  ],
  [
    "adding a key to a member with roles",
    { kind: "add_key", staff: ID, key: "MQ", roles: ["moderator", "auditor"] },
    false,
    `${ADD_KEY} They hold Moderator and Auditor. Moderator: ${t("role_does.moderator")} ${AUDITOR}`,
  ],
  [
    "adding a key to a member without a role",
    { kind: "add_key", staff: ID, key: "MQ", roles: [] },
    false,
    `${ADD_KEY} ${t("keys.add_no_role")}`,
  ],
])("the question before %s says who and what follows", (_, change, self, expected) => {
  expect(questionOf(t, intl, change, self)).toBe(expected);
});

test.each([
  ["a key of another device", OTHER_KEY, "Key 3f2a9c1b, added Jan 1, 2026, 12:00 AM"],
  ["the key of this device", KEY, "Key 3f2a9c1b, added Jan 1, 2026, 12:00 AM, this device"],
])("%s shows in the row by its short id and when it was added", (_, own, expected) => {
  expect(keyLine(t, intl, key(KEY), own)).toBe(expected);
});

function problem(status: number, code: string | null): ApiProblem {
  const body = { type: "about:blank", title: null, detail: null, instance: null, pointer: null };
  return new ApiProblem(status, { ...body, block: null, objects: null, code }, {}, new Headers());
}

const addKey: Change = { kind: "add_key", staff: ID, key: "MQ", roles: [] };
test.each<[string, ApiError, Sent, Change?]>([
  ["last_owner", problem(409, "last_owner"), { kind: "refused", refusal: "change.last_owner" }],
  [
    "last_owner to a key revoked",
    problem(409, "last_owner"),
    { kind: "refused", refusal: "keys.last_owner" },
    revokeKey,
  ],
  [
    "member_revoked",
    problem(409, "member_revoked"),
    { kind: "stale", refusal: "change.member_revoked" },
  ],
  [
    "member_revoked to a key added",
    problem(409, "member_revoked"),
    { kind: "stale", refusal: "change.member_revoked" },
    addKey,
  ],
  ["not_found", problem(404, "not_found"), { kind: "stale", refusal: "change.not_found" }],
  [
    "not_found to a key revoked",
    problem(404, "not_found"),
    { kind: "stale", refusal: "keys.not_found" },
    revokeKey,
  ],
  [
    "key_unavailable to a key added",
    problem(409, "key_unavailable"),
    { kind: "key", error: null },
    addKey,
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
  ["lost answer to a key revoked", new ApiNetworkError(false), { kind: "lost" }, revokeKey],
])("the hub's %s has its meaning for the change", (_, error, expected, change = gain) => {
  expect(sentOf(error, change)).toEqual(expected);
});

// The hub answers `key_unavailable` both for another member's key and for
// a revoked one; the list read before the question tells which, if it holds the key.
test.each([
  [
    "another member's revoked key",
    [{ ...holder([], [key(KEY, 5)]), staff: ME }],
    "keys.error.revoked",
  ],
  [
    "a key of another member who was revoked",
    [{ ...holder([], [key(KEY)]), staff: ME, revoked_at: 5 }],
    "keys.error.revoked",
  ],
  [
    "another member's current key",
    [{ ...holder([], [key(KEY)]), staff: ME }],
    "keys.error.other_member",
  ],
  [
    "a current key of this member, which was revoked since",
    [holder([], [key(KEY)])],
    "keys.error.revoked",
  ],
  ["a key the list does not hold", [holder([], [])], "keys.error.unavailable"],
])("%s refused to a member is said as such", (_, members, expected) => {
  expect(unavailableOf(members, ID, KEY)).toBe(expected);
});

const gain: Change = {
  kind: "roles",
  staff: ID,
  roles: ["moderator", "auditor"],
  gained: ["auditor"],
  lost: [],
};
const member = (roles: StaffRole[], revoked_at: number | null = null) => [
  { staff: ME, roles: ["owner" as const], enrolled_at: 1, keys: [], revoked_at: null },
  { staff: ID, roles, enrolled_at: 2, keys: [], revoked_at },
];
const toRevoke: KeyToRevoke = { kind: "revoke_key", staff: ID, keyId: KEY, own: false };
// The members read just before the question, for a change computed
// against the Moderator role the form opened with.
test.each<[string, Parameters<typeof checkedOf>[0], Checked, Parameters<typeof checkedOf>[2]?]>([
  ["holds the roles the form opened with", member(["moderator"]), { kind: "ask", change: gain }],
  [
    "had their roles changed since",
    member(["moderator", "owner"]),
    { kind: "moved", roles: ["moderator", "owner"] },
  ],
  [
    "was revoked since",
    member(["moderator"], 3),
    { kind: "stale", refusal: "change.member_revoked" },
  ],
  ["is gone", member([]).slice(0, 1), { kind: "stale", refusal: "change.not_found" }],
  [
    "gets a key, with the roles they hold now",
    member(["auditor"]),
    { kind: "ask", change: { ...addKey, roles: ["auditor"] } },
    addKey,
  ],
  [
    "keeps another key besides the one revoked, a revoked one aside",
    [holder(["moderator"], [key(KEY), key(OTHER_KEY), key("aa", 5)])],
    { kind: "ask", change: revokeKey },
    toRevoke,
  ],
  [
    "is an owner whose other key was revoked since",
    [holder(["owner"], [key(KEY), key(OTHER_KEY, 5)])],
    { kind: "ask", change: { ...revokeKey, last: true, owner: true } },
    toRevoke,
  ],
  [
    "had the key revoked since",
    [holder([], [key(KEY, 5), key(OTHER_KEY)])],
    { kind: "stale", refusal: "keys.revoked_meanwhile" },
    toRevoke,
  ],
  [
    "does not hold the key",
    [holder([], [key(OTHER_KEY)])],
    { kind: "stale", refusal: "keys.not_found" },
    toRevoke,
  ],
  [
    "could not be read",
    new ApiNetworkError(false),
    { kind: "unread", refusal: "refusal.unreachable" },
  ],
])("a member who %s gets the question or not", (_, read, expected, change = gain) => {
  expect(checkedOf(read, ["moderator"], change)).toEqual(expected);
});

const roles = (staff: string): Change => ({
  kind: "roles",
  staff,
  roles: [],
  gained: [],
  lost: ["moderator"],
});
test.each<[string, Change, { readMe: boolean; announce: AdminMessageId }, boolean?]>([
  ["roles of another member", roles(ID), { readMe: false, announce: "change.roles_set" }],
  ["their own roles", roles(ME), { readMe: true, announce: "change.roles_set" }],
  [
    "a revocation of another member",
    { kind: "revoke", staff: ID },
    { readMe: false, announce: "change.revoked" },
  ],
  [
    "their own revocation",
    { kind: "revoke", staff: ME },
    { readMe: true, announce: "change.revoked" },
  ],
  ["a key added", addKey, { readMe: false, announce: "keys.added" }],
  ["a key the member held already", addKey, { readMe: false, announce: "keys.held" }, true],
  [
    "another key of their own",
    { ...revokeKey, staff: ME },
    { readMe: false, announce: "keys.revoked" },
  ],
  ["this device's key", { ...revokeKey, own: true }, { readMe: true, announce: "keys.revoked" }],
])(
  "after an owner changes %s, the app reads who they are again or not",
  (_, change, expected, held = false) => {
    expect(afterOf(change, ME, held)).toEqual(expected);
  },
);

test("each action's name for screen readers names the member, the key and when it was added, and holds the label's words", () => {
  const missing = (["en", "de"] as const).flatMap((locale) => {
    const named = createIntl({ locale, messages: ADMIN_MESSAGES[locale] });
    return (["change.roles", "change.revoke", "change.add_key", "keys.revoke"] as const).flatMap(
      (id) => {
        const label = named.formatMessage({ id });
        const name = named.formatMessage(
          { id: `${id}_name` },
          { staff: ID, key: "3f2a9c1b", added: "1.1.2026" },
        );
        const named_ = name.includes(label) && name.includes(ID);
        return named_ &&
          (id !== "keys.revoke" || (name.includes("3f2a9c1b") && name.includes("1.1.2026")))
          ? []
          : [`${locale}: ${name}`];
      },
    );
  });
  expect(missing).toEqual([]);
});
