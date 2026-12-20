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
  questionOf,
  rolesChange,
  type Sent,
  sentOf,
} from "../staff/change";
import { ROLES } from "../staff/enrol";

const intl = createIntl({ locale: "en", messages: ADMIN_MESSAGES.en });
const t: Format = (id, values) => intl.formatMessage({ id }, values);
const list = (items: string[]) => intl.formatList(items);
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
    expect(change && questionOf(t, list, change, self)).toBe(expected);
  },
);

test.each([
  ["another member", false, `Revoke ${ID}? ${t("change.revoke_facts")}`],
  [
    "the owner themselves",
    true,
    `Revoke ${ID}? ${t("change.revoke_facts")} ${t("change.revoke_self")}`,
  ],
])("the question before revoking %s says who and what follows", (_, self, expected) => {
  expect(questionOf(t, list, { kind: "revoke", staff: ID }, self)).toBe(expected);
});

function problem(status: number, code: string | null): ApiProblem {
  const body = { type: "about:blank", title: null, detail: null, instance: null, pointer: null };
  return new ApiProblem(status, { ...body, block: null, objects: null, code }, {}, new Headers());
}

test.each<[string, ApiError, Sent]>([
  ["last_owner", problem(409, "last_owner"), { kind: "refused", refusal: "change.last_owner" }],
  [
    "member_revoked",
    problem(409, "member_revoked"),
    { kind: "stale", refusal: "change.member_revoked" },
  ],
  ["not_found", problem(404, "not_found"), { kind: "stale", refusal: "change.not_found" }],
  [
    "missing_permission",
    problem(403, "missing_permission"),
    { kind: "refused", refusal: "refusal.missing_permission" },
  ],
  ["not_staff", problem(401, "not_staff"), { kind: "refused", refusal: "refusal.not_staff" }],
  ["a server error with no code", problem(500, null), { kind: "lost" }],
  ["no answer", new ApiNetworkError(false), { kind: "lost" }],
  ["a gateway's page", new ApiResponseError(504, "not_a_problem", new Headers()), { kind: "lost" }],
])("the hub's %s has its meaning for the change", (_, error, expected) => {
  expect(sentOf(error)).toEqual(expected);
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
// The members read just before the question, for a change computed
// against the Moderator role the form opened with.
test.each<[string, Parameters<typeof checkedOf>[0], Checked]>([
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
    "could not be read",
    new ApiNetworkError(false),
    { kind: "unread", refusal: "refusal.unreachable" },
  ],
])("a member who %s gets the question or not", (_, read, expected) => {
  expect(checkedOf(read, ["moderator"], gain)).toEqual(expected);
});

const roles = (staff: string): Change => ({
  kind: "roles",
  staff,
  roles: [],
  gained: [],
  lost: ["moderator"],
});
test.each<[string, Change, { readMe: boolean; announce: AdminMessageId }]>([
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
])("after an owner changes %s, the app reads who they are again or not", (_, change, expected) => {
  expect(afterOf(change, ME)).toEqual(expected);
});

test("each action's name for screen readers names the member and holds the label's words", () => {
  const missing = (["en", "de"] as const).flatMap((locale) => {
    const named = createIntl({ locale, messages: ADMIN_MESSAGES[locale] });
    return (["roles", "revoke"] as const).flatMap((action) => {
      const label = named.formatMessage({ id: `change.${action}` });
      const name = named.formatMessage({ id: `change.${action}_name` }, { staff: ID });
      return name.includes(label) && name.includes(ID) ? [] : [`${locale}: ${name}`];
    });
  });
  expect(missing).toEqual([]);
});
