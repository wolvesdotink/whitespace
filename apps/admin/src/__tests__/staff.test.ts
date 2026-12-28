import {
  type ApiError,
  ApiNetworkError,
  ApiProblem,
  ApiResponseError,
} from "@whitespace/api-client";
import { connectOrigins, writePolicy } from "../../scripts/policy";
import { readHub, readOps } from "../device/hub";
import { endsSignIn, type Refusal, readsMeAgain, refusalOf } from "../staff/refusal";
import { sectionsFor } from "../staff/sections";
import { parseStaffId } from "../staff/staffId";

const ID = "9a3e8d7b41c2a6e0f1d2c3b4a5965f0c";

test.each([
  ["the hub's form", ID, ID],
  ["spaces around it, as a copy brings", ` ${ID}\n`, ID],
  ["upper case", ID.toUpperCase(), null],
  ["one digit short", ID.slice(1), null],
  ["one digit more", `${ID}0`, null],
  ["a letter past f", `${ID.slice(1)}g`, null],
  ["a space inside", `${ID.slice(0, 16)} ${ID.slice(16)}`, null],
  ["nothing", "", null],
])("a staff id with %s parses to %s", (_, text, expected) => {
  expect(parseStaffId(text)).toBe(expected);
});

function problem(status: number, code: string | null): ApiProblem {
  return new ApiProblem(
    status,
    {
      type: "about:blank",
      title: null,
      detail: null,
      instance: null,
      pointer: null,
      block: null,
      objects: null,
      code,
    },
    {},
    new Headers(),
  );
}

// Who `GET /staff/me` says this member is may be out of date after the
// refusals that read it again. When that read itself fails, only
// `not_staff` signs the member out.
test.each<[string, ApiError, Refusal, boolean, boolean]>([
  ["not_staff", problem(401, "not_staff"), "refusal.not_staff", true, true],
  ["not_yet_valid", problem(401, "not_yet_valid"), "refusal.clock", false, false],
  ["expired", problem(401, "expired"), "refusal.clock", false, false],
  ["replayed", problem(401, "replayed"), "refusal.replayed", false, false],
  [
    "missing_permission",
    problem(403, "missing_permission"),
    "refusal.missing_permission",
    true,
    false,
  ],
  ["rate_limited", problem(429, "rate_limited"), "refusal.rate_limited", false, false],
  ["a code of a staff change", problem(409, "last_owner"), "refusal.other", false, false],
  [
    "a code this app does not know",
    problem(401, "from_a_newer_hub"),
    "refusal.other",
    false,
    false,
  ],
  ["a problem without a code", problem(500, null), "refusal.other", false, false],
  ["no answer", new ApiNetworkError(false), "refusal.unreachable", false, false],
  [
    "an answer that is no problem",
    new ApiResponseError(502, "not_a_problem", new Headers()),
    "refusal.other",
    false,
    false,
  ],
])(
  "the hub's %s gets its sentence, reads who this is again or not, and ends the sign-in or not",
  (_, error, expected, again, out) => {
    expect(refusalOf(error)).toBe(expected);
    expect(readsMeAgain(expected)).toBe(again);
    expect(endsSignIn(expected)).toBe(out);
  },
);

test.each([
  [
    "an owner",
    [
      "manage_staff",
      "moderate",
      "read_staff_log",
      "operate_infrastructure",
      "enter_costs",
      "curate",
    ],
    [
      "/staff",
      "/moderation",
      "/information",
      "/log",
      "/transparency",
      "/infrastructure",
      "/costs",
      "/payments",
      "/collections",
    ],
  ],
  ["an operator", ["operate_infrastructure"], ["/infrastructure"]],
  ["a moderator", ["moderate"], ["/moderation"]],
  ["an auditor", ["read_staff_log"], ["/log", "/transparency"]],
  ["a finance member", ["enter_costs"], ["/costs", "/payments"]],
  ["a curator", ["curate"], ["/collections"]],
  ["a member with no role", [], []],
] as const)("the navigation of %s holds %j", (_, permissions, expected) => {
  expect(sectionsFor(permissions).map((section) => section.href)).toEqual(expected);
});

// The hub's origin goes into the page's content security policy, so the
// app and the script that writes the policy refuse the same settings.
test.each([
  ["a wildcard host", "https://*"],
  ["a wildcard subdomain", "https://*.hub.example"],
  ["a host that ends the directive", "https://hub.example;img-src"],
  ["cleartext beyond this machine", "http://hub.example"],
])(
  "a hub or operations service setting with %s reaches neither the app nor the policy",
  (_, url) => {
    expect(readHub(url, "AQID")).toBeNull();
    expect(() => writePolicy("no export is read", url)).toThrow("cannot go into the policy");
    expect(readOps(url)).toBeNull();
    expect(() => connectOrigins("https://hub.example", url)).toThrow("cannot go into the policy");
  },
);

test.each([
  ["a path", "https://ops.example/ops"],
  ["a query", "https://ops.example/?a=b"],
  ["a fragment", "https://ops.example/#a"],
])("an operations service setting with %s is not an origin", (_, url) => {
  expect(readOps(url)).toBeNull();
  expect(() => connectOrigins("https://hub.example", url)).toThrow("an origin alone");
});

test("a hub or operations service over https or on this machine is taken, and the policy names exactly those", () => {
  expect(readHub("https://hub.example/", "AQID")?.baseUrl).toBe("https://hub.example");
  expect(readHub("http://127.0.0.1:4000", "AQID")?.baseUrl).toBe("http://127.0.0.1:4000");
  expect(readOps("https://ops.example/")?.baseUrl).toBe("https://ops.example");
  expect(readOps("http://127.0.0.1:8090")?.baseUrl).toBe("http://127.0.0.1:8090");
  expect(readOps(undefined)).toBeNull();
  expect(connectOrigins("https://hub.example/api")).toBe("https://hub.example");
  expect(connectOrigins("https://hub.example/api", "https://ops.example")).toBe(
    "https://hub.example https://ops.example",
  );
});
