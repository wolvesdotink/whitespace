import {
  type ApiError,
  ApiNetworkError,
  ApiProblem,
  ApiRedirectError,
  ApiResponseError,
} from "@whitespace/api-client";
import { ADMIN_MESSAGES } from "@whitespace/i18n/admin";
import { createIntl } from "react-intl";
import { acceptedSaid, rebootable, rebootQuestion, refusedSaid } from "../infra/reboot";
import {
  type InfraRefusal,
  infraRefusalOf,
  type OpsServer,
  retryAt,
  serverLines,
  statusWord,
} from "../infra/servers";

const intl = {
  en: createIntl({ locale: "en", timeZone: "UTC", messages: ADMIN_MESSAGES.en }),
  de: createIntl({ locale: "de", timeZone: "UTC", messages: ADMIN_MESSAGES.de }),
};

test.each([
  ["running", "running", "läuft"],
  ["initializing", "being set up", "wird eingerichtet"],
  ["starting", "starting", "startet"],
  ["stopping", "stopping", "hält an"],
  ["off", "off", "aus"],
  ["deleting", "being deleted", "wird gelöscht"],
  ["migrating", "moving to another host", "zieht auf einen anderen Host um"],
  ["rebuilding", "being rebuilt", "wird neu aufgesetzt"],
  ["unknown", "unknown to the provider", "dem Anbieter unbekannt"],
  ["unrecognised", /^the provider names a status/, /^der Anbieter nennt einen Zustand/],
  ["a status of a newer service", /^the provider names a status/, /^der Anbieter nennt/],
])("the status %s reads %s", (status, en, de) => {
  const id = statusWord(status === "a status of a newer service" ? "hibernating" : status);
  expect(intl.en.formatMessage({ id })).toMatch(en);
  expect(intl.de.formatMessage({ id })).toMatch(de);
});

function server(service: string | null, role: string | null): OpsServer {
  return {
    id: 4711,
    name: "example-hub-1",
    status: "running",
    server_type: "cpx22",
    cores: 2,
    memory_gb: 4.5,
    disk_gb: 80,
    location: "fsn1",
    country: "DE",
    created: 1793611800,
    service,
    role,
  };
}

test.each([
  ["both labels", "example", "hub", "For service example, role hub", true],
  ["a service label alone", "example", null, "For service example, with no role label", true],
  ["a role label alone", null, "hub", "Role hub, with no service label", false],
  [
    "no label",
    null,
    null,
    "No labels: the declared infrastructure did not make this server.",
    false,
  ],
  [
    "a label with a hidden mark",
    "exa\u202Emple",
    "hub",
    "For service exa[U+202E]mple, role hub",
    true,
  ],
])(
  "a server with %s says what it is for, and whether it offers a reboot",
  (_, service, role, purpose, offers) => {
    expect(serverLines(intl.en, server(service, role))).toEqual([
      "Type cpx22: 2 cores, 4.5 GB memory, 80 GB disk",
      "Location fsn1, country DE",
      "Created Nov 2, 2026, 9:30 AM",
      purpose,
    ]);
    expect(rebootable(server(service, role))).toBe(offers);
  },
);

test.each([
  [
    "a role",
    "hub",
    "Reboot example-hub-1, id 4711, role hub? ",
    "example-hub-1, Id 4711, Rolle hub neu starten? ",
  ],
  ["no role", null, "Reboot example-hub-1, id 4711? ", "example-hub-1, Id 4711 neu starten? "],
])("the question names the server with %s and says what a reboot does", (_, role, en, de) => {
  const question = rebootQuestion(intl.en, server("example", role));
  expect(question.startsWith(en)).toBe(true);
  for (const part of ["gracefully", "interrupted", "staff log", "no second operator"]) {
    expect(question).toContain(part);
  }
  expect(rebootQuestion(intl.de, server("example", role)).startsWith(de)).toBe(true);
});

test.each<[string, unknown, unknown, number | undefined, string, number | undefined]>([
  ["a first answer", 13, "running", undefined, "infra.reboot.accepted", 13],
  ["the same action again", 13, "running", 13, "infra.reboot.repeat", 13],
  ["another action", 14, "success", 13, "infra.reboot.accepted", 14],
  ["an action that failed at once", 14, "error", 13, "infra.reboot.failed", 13],
  ["no action id", undefined, "running", undefined, "infra.reboot.unreadable", undefined],
  ["a status it does not know", 14, "paused", 13, "infra.reboot.unreadable", 13],
])(
  "a 202 with %s says what it holds and keeps the right action",
  (_, id, status, held, sentence, keep) => {
    const { said, keep: kept } = acceptedSaid({ action_id: id, status }, held);
    expect([said.sentence, said.alert, kept]).toEqual([
      sentence,
      !["infra.reboot.accepted", "infra.reboot.repeat"].includes(sentence),
      keep,
    ]);
  },
);

function problem(status: number, code: string | null, headers: Record<string, string> = {}) {
  const members = {
    type: "about:blank",
    title: null,
    detail: null,
    instance: null,
    pointer: null,
    block: null,
    objects: null,
    code,
  };
  return new ApiProblem(status, members, {}, new Headers(headers));
}

const DATE = "Mon, 21 Dec 2026 12:00:00 GMT";
const LATER = Date.parse("2026-12-21T12:00:42Z");
const waits = { date: DATE, "retry-after": "42" };

test.each<[string, ApiError, InfraRefusal, number | null]>([
  ["token_refused", problem(502, "token_refused", waits), "infra.refusal.token_refused", null],
  [
    "provider_rate_limited",
    problem(502, "provider_rate_limited", waits),
    "infra.refusal.provider_rate_limited",
    LATER,
  ],
  [
    "provider_unavailable",
    problem(502, "provider_unavailable", waits),
    "infra.refusal.provider_unavailable",
    LATER,
  ],
  [
    "provider_answer_unusable",
    problem(502, "provider_answer_unusable", waits),
    "infra.refusal.provider_answer_unusable",
    LATER,
  ],
  [
    "servers_changed",
    problem(502, "servers_changed", waits),
    "infra.refusal.servers_changed",
    LATER,
  ],
  [
    "a 502 without its Date",
    problem(502, "servers_changed", { "retry-after": "42" }),
    "infra.refusal.servers_changed",
    null,
  ],
  ["not_staff", problem(401, "not_staff", waits), "refusal.not_staff", null],
  ["expired", problem(401, "expired"), "refusal.clock", null],
  ["replayed", problem(401, "replayed"), "refusal.replayed", null],
  ["missing_permission", problem(403, "missing_permission"), "refusal.missing_permission", null],
  ["a proxy's rate limit", problem(429, "rate_limited"), "refusal.rate_limited", null],
  [
    "a code this app does not know",
    problem(502, "from_a_newer_service"),
    "infra.refusal.other",
    null,
  ],
  ["no answer", new ApiNetworkError(false), "infra.refusal.unreachable", null],
  [
    "a gateway's page",
    new ApiResponseError(502, "not_a_problem", new Headers()),
    "infra.refusal.not_ops",
    null,
  ],
  ["a redirect", new ApiRedirectError(302, false), "infra.refusal.not_ops", null],
])("the service's %s gets its sentence and when reading again helps", (_, error, refusal, at) => {
  expect(infraRefusalOf(error)).toBe(refusal);
  expect(retryAt(error)).toBe(at);
});

test.each<[string, ApiError, string, number | null]>([
  ["server_not_found", problem(404, "server_not_found"), "infra.reboot.server_not_found", null],
  [
    "server_not_declared",
    problem(409, "server_not_declared"),
    "infra.reboot.server_not_declared",
    null,
  ],
  ["server_busy", problem(409, "server_busy"), "infra.reboot.server_busy", null],
  ["token_read_only", problem(502, "token_read_only", waits), "infra.reboot.token_read_only", null],
  ["token_refused", problem(502, "token_refused", waits), "infra.refusal.token_refused", null],
  [
    "provider_rate_limited",
    problem(502, "provider_rate_limited", waits),
    "infra.refusal.provider_rate_limited",
    LATER,
  ],
  [
    "servers_changed",
    problem(502, "servers_changed", waits),
    "infra.refusal.servers_changed",
    LATER,
  ],
  [
    "provider_unavailable",
    problem(502, "provider_unavailable", waits),
    "infra.reboot.provider_unavailable",
    null,
  ],
  [
    "provider_answer_unusable",
    problem(502, "provider_answer_unusable", waits),
    "infra.reboot.provider_answer_unusable",
    null,
  ],
  ["missing_permission", problem(403, "missing_permission"), "refusal.missing_permission", null],
  ["no answer", new ApiNetworkError(false), "infra.reboot.lost", null],
  [
    "a gateway's page",
    new ApiResponseError(504, "not_a_problem", new Headers()),
    "infra.reboot.lost",
    null,
  ],
])("a reboot refused with %s gets its sentence", (_, error, sentence, at) => {
  const said = refusedSaid(error);
  expect([said.sentence, said.retryAt, said.alert]).toEqual([sentence, at, true]);
});
