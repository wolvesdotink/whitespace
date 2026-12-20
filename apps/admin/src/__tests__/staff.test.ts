import {
  type ApiError,
  ApiNetworkError,
  ApiProblem,
  ApiResponseError,
} from "@whitespace/api-client";
import { type Refusal, refusalOf } from "../staff/refusal";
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

test.each<[string, ApiError, Refusal]>([
  ["not_staff", problem(401, "not_staff"), "refusal.not_staff"],
  ["not_yet_valid", problem(401, "not_yet_valid"), "refusal.clock"],
  ["expired", problem(401, "expired"), "refusal.clock"],
  ["replayed", problem(401, "replayed"), "refusal.replayed"],
  ["missing_permission", problem(403, "missing_permission"), "refusal.missing_permission"],
  ["rate_limited", problem(429, "rate_limited"), "refusal.rate_limited"],
  ["a code of a staff change", problem(409, "last_owner"), "refusal.other"],
  ["a code this app does not know", problem(401, "from_a_newer_hub"), "refusal.other"],
  ["a problem without a code", problem(500, null), "refusal.other"],
  ["no answer", new ApiNetworkError(false), "refusal.unreachable"],
  [
    "an answer that is no problem",
    new ApiResponseError(502, "not_a_problem", new Headers()),
    "refusal.other",
  ],
])("the hub's %s gets its sentence", (_, error, expected) => {
  expect(refusalOf(error)).toBe(expected);
});

test.each([
  ["an owner", ["manage_staff", "moderate", "read_staff_log"], ["/staff"]],
  ["a moderator", ["moderate"], []],
  ["a member with no role", [], []],
  ["the variant name the API document lists", ["ManageStaff"], []],
])("the navigation of %s holds %j", (_, permissions, expected) => {
  expect(sectionsFor(permissions).map((section) => section.href)).toEqual(expected);
});
