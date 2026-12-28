import {
  type ApiError,
  ApiNetworkError,
  ApiProblem,
  ApiRedirectError,
  ApiResponseError,
} from "@whitespace/api-client";
import type { StaffOpsClient } from "@whitespace/crypto";
import { ADMIN_MESSAGES } from "@whitespace/i18n/admin";
import { createIntl } from "react-intl";
import { type Loads, loadSaid, readLoads, type ServerLoad } from "../infra/load";
import {
  type OpsProgram,
  programLines,
  programStatusWord,
  versionsSentence,
} from "../infra/programs";
import {
  acceptedSaid,
  endRefusedSaid,
  endSaid,
  type Held,
  rebootable,
  rebootQuestion,
  refusedSaid,
} from "../infra/reboot";
import {
  type InfraRefusal,
  infraRefusalOf,
  type OpsServer,
  retryAt,
  serverLines,
  statusWord,
} from "../infra/servers";
import { type OpsVolume, volumeLines, volumeStatusWord } from "../infra/volumes";

const intl = {
  en: createIntl({ locale: "en", timeZone: "UTC", messages: ADMIN_MESSAGES.en }),
  de: createIntl({ locale: "de", timeZone: "UTC", messages: ADMIN_MESSAGES.de }),
};

test.each([
  ["running", "running"],
  ["initializing", "being set up"],
  ["starting", "starting"],
  ["stopping", "stopping"],
  ["off", "off"],
  ["deleting", "being deleted"],
  ["migrating", "moving to another host"],
  ["rebuilding", "being rebuilt"],
  ["unknown", "unknown to the provider"],
  ["hibernating", /^the provider names a status/],
])("the status %s reads %s", (status, en) => {
  const id = statusWord(status);
  expect(intl.en.formatMessage({ id })).toMatch(en);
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
  ["a role", "hub", "Reboot example-hub-1, id 4711, role hub? "],
  ["no role", null, "Reboot example-hub-1, id 4711? "],
])("the question names the server with %s and says what a reboot does", (_, role, en) => {
  const question = rebootQuestion(intl.en, server("example", role));
  expect(question.startsWith(en)).toBe(true);
  for (const part of ["gracefully", "interrupted", "staff log", "no second operator"]) {
    expect(question).toContain(part);
  }
});

const read: Held = { action: 13, end: endSaid({ action_id: 13, status: "success" }, 13) };

test.each<[string, unknown, unknown, Held | undefined, string, Held | undefined]>([
  ["a first answer", 13, "running", undefined, "infra.reboot.accepted", { action: 13, end: null }],
  ["the same action again", 13, "running", read, "infra.reboot.repeat", read],
  ["another action", 14, "success", read, "infra.reboot.accepted", { action: 14, end: null }],
  ["an action that failed at once", 14, "error", read, "infra.reboot.failed", undefined],
  ["the same action, which failed since", 13, "error", read, "infra.reboot.failed", read],
  ["no action id", undefined, "running", undefined, "infra.reboot.unreadable", undefined],
  ["a status it does not know", 14, "paused", read, "infra.reboot.unreadable", read],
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

test("an answer that is no object cannot be read, and changes nothing the page holds", () => {
  expect(acceptedSaid(null, read)).toMatchObject({
    said: { sentence: "infra.reboot.unreadable" },
    keep: read,
  });
  expect(endSaid(null, 13).sentence).toBe("infra.reboot.end.unreadable");
});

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
  ["actions_off", problem(403, "actions_off"), "infra.reboot.actions_off", null],
  ["server_not_found", problem(404, "server_not_found"), "infra.reboot.server_not_found", null],
  ["token_read_only", problem(502, "token_read_only", waits), "infra.reboot.token_read_only", null],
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

test.each<[string, Record<string, unknown>, string, boolean, string | undefined]>([
  ["running", { status: "running" }, "infra.reboot.end.running", false, undefined],
  ["success", { status: "success" }, "infra.reboot.end.success", false, undefined],
  [
    "error with a code",
    { status: "error", error_code: "action_failed" },
    "infra.reboot.end.error",
    true,
    "action_failed",
  ],
  [
    "error without a code",
    { status: "error", error_code: null },
    "infra.reboot.end.error_uncoded",
    true,
    undefined,
  ],
  [
    "error with a code of another form",
    { status: "error", error_code: "<b>failed</b>" },
    "infra.reboot.end.unreadable",
    true,
    undefined,
  ],
  ["unrecognised", { status: "unrecognised" }, "infra.reboot.end.unrecognised", true, undefined],
  [
    "a status it does not know",
    { status: "paused" },
    "infra.reboot.end.unreadable",
    true,
    undefined,
  ],
  [
    "another action",
    { status: "success", action_id: 14 },
    "infra.reboot.end.unreadable",
    true,
    undefined,
  ],
])("a read of the reboot that answers %s says so", (_, answer, sentence, alert, code) => {
  const said = endSaid({ action_id: 13, status: undefined, ...answer }, 13);
  expect([said.sentence, said.alert, said.code]).toEqual([sentence, alert, code]);
  if (code !== undefined) {
    expect(intl.en.formatMessage({ id: "infra.reboot.end.error" }, { code })).toContain(code);
    expect(intl.de.formatMessage({ id: "infra.reboot.end.error" }, { code })).toContain(code);
  }
});

// --- Load ---

/** The end of the 24 hours, a month after `server()` was created. */
const UNTIL = Date.parse("2026-12-21T12:00:00Z") / 1000;
const HOUR = 3600;

function load(measured: Partial<ServerLoad["measured"]> = {}): ServerLoad {
  return {
    until: UNTIL,
    measured: {
      hours: 24,
      average_cores: 0.4166,
      busiest_cores: 1.5,
      busiest_from: UNTIL - 3 * HOUR,
      sent_bytes: 4_320_000_000,
      ...measured,
    },
  };
}

const none: ServerLoad = { until: UNTIL, measured: null };

/** What the entry of `shown` says once its load `read` is here, with plain spaces before AM and PM. */
function saidOf(locale: "en" | "de", shown: OpsServer, loads: Loads): string[] {
  return loadSaid(intl[locale], shown, loads).map((line) => line.replaceAll("\u202F", " "));
}
const WINDOW = "Load in the 24 hours until Dec 21, 2026, 12:00 PM";
const CORES =
  "Busy cores, of 2: 0.42 on average, 1.5 in the busiest hour, from 9:00 AM to 10:00 AM";
const SENT = "Sent over the public interface: 4.32 GB";

test.each<[string, Partial<OpsServer>, ServerLoad, (string | RegExp)[]]>([
  ["a whole day", {}, load(), [WINDOW, CORES, SENT]],
  [
    "almost nothing to do",
    {},
    load({ average_cores: 0.0031, busiest_cores: 0.0044, sent_bytes: 1234 }),
    [WINDOW, /: 0\.0031 on average, 0\.0044 in/, "Sent over the public interface: 0.00123 MB"],
  ],
  [
    "gaps in the day",
    {},
    load({ hours: 1 }),
    [WINDOW, CORES, SENT, /^The numbers cover 1 hour of these 24\./],
  ],
  [
    "a creation within the day",
    { created: UNTIL - 5 * HOUR },
    load({ hours: 5 }),
    [WINDOW, CORES, SENT, /^The server was created within .* cover 5 hours of them\.$/],
  ],
  ["been off since", { status: "off" }, load(), [WINDOW, CORES, SENT, /^The server is off now/]],
  ["no number", {}, none, [WINDOW, /^The provider has no numbers .* not off\. Look/]],
  ["no number and is off", { status: "off" }, none, [WINDOW, /no numbers .* is off now\.$/]],
  [
    "no number and is new",
    { created: UNTIL - HOUR + 1, status: "initializing" },
    none,
    [WINDOW, /^No numbers yet/],
  ],
])("the load of a server that has %s says so", (_, about, read, lines) => {
  const shown = { ...server("example", "hub"), ...about };
  const loads: Loads = { reading: false, read: new Map([[shown.id, read]]), ended: null };
  expect(saidOf("en", shown, loads)).toEqual(
    lines.map((line) => (typeof line === "string" ? line : expect.stringMatching(line))),
  );
  expect(saidOf("de", shown, loads)).toHaveLength(lines.length);
});

const lost = new ApiNetworkError(false);
const forbidden = problem(403, "missing_permission");
const unusable = problem(502, "provider_answer_unusable", waits);
const unavailable = problem(502, "provider_unavailable", waits);

test.each<[string, ApiError, ApiError | null, unknown]>([
  ["is of a server that is gone", problem(404, "server_not_found"), null, /^No load: the provider/],
  ["cannot be used", unusable, null, /^The provider's answer cannot be used/],
  ["met a provider that is down", unavailable, unavailable, undefined],
  ["got no answer from the service", lost, lost, undefined],
  ["the role no longer allows", forbidden, forbidden, undefined],
])(
  "after a load that %s, the next server is read only if it can fare better",
  async (_, error, ended, sentence) => {
    const servers = [1, 2, 3].map((id) => ({ ...server("example", "hub"), id }));
    const asked: number[] = [];
    const shown: Loads[] = [];
    const ops: Pick<StaffOpsClient, "load"> = {
      load: async (id) => {
        asked.push(id);
        if (id === 2) return { ok: false, error };
        return { ok: true, status: 200, data: load(), headers: new Headers() };
      },
    };
    const signal = new AbortController().signal;
    expect(await readLoads(ops, servers, signal, (loads) => shown.push(loads))).toEqual(ended);

    expect(asked).toEqual(ended === null ? [1, 2, 3] : [1, 2]);
    const said = (loads: Loads | undefined) =>
      servers.map((one) => (loads === undefined ? undefined : saidOf("en", one, loads)[0]));
    expect(said(shown.at(0))).toEqual([WINDOW, "Reading the load", "Reading the load"]);
    const rest = ended === null ? WINDOW : undefined;
    expect(said(shown.at(-1))).toEqual([
      WINDOW,
      sentence instanceof RegExp ? expect.stringMatching(sentence) : undefined,
      rest,
    ]);
  },
);

// --- Volumes ---

function volume(
  service: string | null,
  role: string | null,
  serverId: number | null = 4711,
  isProtected = true,
): OpsVolume {
  return {
    id: 200,
    name: "example-database-data",
    status: "available",
    size_gb: 50,
    location: "fsn1",
    country: "DE",
    created: 1793611800,
    server: serverId,
    protected: isProtected,
    service,
    role,
  };
}

const listedServers: readonly OpsServer[] = [server("example", "hub")];

test.each([
  ["available", "available"],
  ["creating", "being created"],
  ["resizing", /^the provider names a status/],
])("the volume status %s reads %s", (status, en) => {
  const id = volumeStatusWord(status);
  expect(intl.en.formatMessage({ id })).toMatch(en);
});

const hiddenServer: readonly OpsServer[] = [{ ...server("example", "hub"), name: "hub\u200B1" }];

test.each<[string, OpsVolume, readonly OpsServer[] | null, string[]]>([
  [
    "both labels, attached to a listed server",
    volume("example", "database"),
    listedServers,
    [
      "50 GB",
      "Location fsn1, country DE",
      "Created Nov 2, 2026, 9:30 AM",
      "Deletion is protected.",
      "For service example, role database",
      "Attached to server example-hub-1.",
    ],
  ],
  [
    "no label",
    volume(null, null, 4711, false),
    listedServers,
    [
      "50 GB",
      "Location fsn1, country DE",
      "Created Nov 2, 2026, 9:30 AM",
      "Deletion is not protected.",
      "No labels: the declared infrastructure did not make this volume.",
      "Attached to server example-hub-1.",
    ],
  ],
  [
    "attached with servers not read",
    volume("example", "database"),
    null,
    [
      "50 GB",
      "Location fsn1, country DE",
      "Created Nov 2, 2026, 9:30 AM",
      "Deletion is protected.",
      "For service example, role database",
      "Attached to server id 4711.",
    ],
  ],
  [
    "attached to a server not in the list",
    volume("example", "database", 9999),
    listedServers,
    [
      "50 GB",
      "Location fsn1, country DE",
      "Created Nov 2, 2026, 9:30 AM",
      "Deletion is protected.",
      "For service example, role database",
      "Attached to server id 9999, which is not in the servers list.",
    ],
  ],
  [
    "detached",
    volume("example", "database", null),
    listedServers,
    [
      "50 GB",
      "Location fsn1, country DE",
      "Created Nov 2, 2026, 9:30 AM",
      "Deletion is protected.",
      "For service example, role database",
      "Not attached to a server.",
    ],
  ],
  [
    "a hidden character in the server name",
    volume("example", "database"),
    hiddenServer,
    [
      "50 GB",
      "Location fsn1, country DE",
      "Created Nov 2, 2026, 9:30 AM",
      "Deletion is protected.",
      "For service example, role database",
      "Attached to server hub[U+200B]1.",
    ],
  ],
])("a volume with %s says so", (_, v, servers, expected) => {
  expect(volumeLines(intl.en, v, servers)).toEqual(expected);
});

test.each<[string, ApiError, string, number | null, boolean]>([
  [
    "action_not_found",
    problem(404, "action_not_found"),
    "infra.reboot.end.action_not_found",
    null,
    false,
  ],
  [
    "read_too_soon",
    problem(429, "read_too_soon", waits),
    "infra.reboot.end.read_too_soon",
    LATER,
    false,
  ],
  [
    "token_refused",
    problem(502, "token_refused", waits),
    "infra.refusal.token_refused",
    null,
    false,
  ],
  [
    "provider_rate_limited",
    problem(502, "provider_rate_limited", waits),
    "infra.refusal.provider_rate_limited",
    LATER,
    false,
  ],
  [
    "missing_permission",
    problem(403, "missing_permission"),
    "refusal.missing_permission",
    null,
    true,
  ],
  [
    "a code this app does not know",
    problem(502, "from_a_newer_service"),
    "infra.reboot.end.unreadable",
    null,
    false,
  ],
  ["no answer", new ApiNetworkError(false), "infra.reboot.end.lost", null, false],
  [
    "a gateway's page",
    new ApiResponseError(504, "not_a_problem", new Headers()),
    "infra.reboot.end.lost",
    null,
    false,
  ],
])("a read of the reboot refused with %s gets its sentence", (_, error, sentence, at, readMe) => {
  const said = endRefusedSaid(error);
  expect([said.sentence, said.retryAt, said.alert, said.readMe]).toEqual([
    sentence,
    at,
    true,
    readMe,
  ]);
});

// --- Programs ---

function program(version: string | null, silent = false): OpsProgram {
  return {
    name: "ws-api",
    host: "example-hub-1",
    version,
    started: 1793611800,
    last_seen: 1793615400,
    silent,
  };
}

test.each<[string, OpsProgram, RegExp, string[]]>([
  [
    "runs",
    program("20261224-0123456789ab"),
    /^running$/,
    ["On server example-hub-1", "Version 20261224-0123456789ab", "Started Nov 2, 2026, 9:30 AM"],
  ],
  [
    "runs from files nobody committed",
    program("20261224-0123456789ab-modified"),
    /^running$/,
    [
      "On server example-hub-1",
      "Version 20261224-0123456789ab-modified",
      "Packed from files that nobody committed, so no commit shows what runs.",
      "Started Nov 2, 2026, 9:30 AM",
    ],
  ],
  [
    "is silent and has no version",
    program(null, true),
    /^not heard from/,
    [
      "On server example-hub-1",
      "No version: deploy/release.sh did not build this program.",
      "Started Nov 2, 2026, 9:30 AM",
      "Last seen Nov 2, 2026, 10:30 AM",
    ],
  ],
])("a program that %s says so", (_, shown, status, lines) => {
  expect(intl.en.formatMessage({ id: programStatusWord(shown) })).toMatch(status);
  expect(programLines(intl.en, shown)).toEqual(lines);
  expect(programLines(intl.de, shown)).toHaveLength(lines.length);
});

test.each<[string, OpsProgram[], ReturnType<typeof versionsSentence>]>([
  ["one version", [program("a"), program("a")], "infra.prog.same"],
  ["two versions", [program("a"), program("b")], "infra.prog.differ"],
  ["a version and none", [program("a"), program(null)], "infra.prog.differ"],
  ["another version that is silent", [program("a"), program("b", true)], "infra.prog.same"],
  ["no word from any", [program("a", true), program("b", true)], "infra.prog.none"],
])("programs with %s", (_, programs, sentence) => {
  expect(versionsSentence(programs)).toBe(sentence);
});
