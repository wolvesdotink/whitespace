// A report without an account (moderation protocol section 1): finding what
// a pasted address names, sending the report, and with its code reading what
// became of it and complaining about that. All unsigned, also on a device that
// is signed in.

import { type ApiError, createApiClient } from "@whitespace/api-client";
import type { Href } from "expo-router";
import { Platform } from "react-native";
import { handleOf } from "../people/resolvePage";
import { checkHandle } from "../profile/rules";
import type { ReportEntry } from "../reports/reports";
import {
  type ComplaintReceived,
  complaintOutcome,
  isAccountId,
  isPostId,
  type NewReport,
  type Outcome,
  type OwnReport,
  type ReportReceipt,
} from "../session/controller";
import { problemOf } from "../session/problems";
import { publicHubUrl } from "../session/publicHub";
import { timedFetch, uncached } from "../session/transport";
import { webAddress } from "../share/webAddress";
import type { Subject } from "./report";

export const OPEN_REPORT_PATH = "/report-content" satisfies Href;

const NOTHING = ["post_not_found", "profile_not_found", "report_not_found"];

/** A read that found nothing, as the hub's code says, or that failed. */
function nothing(error: ApiError): Outcome<null> {
  return error.kind === "problem" && NOTHING.some((code) => error.is(code))
    ? { ok: true, value: null }
    : { ok: false, problem: problemOf(error) };
}

function openHub() {
  const baseUrl = publicHubUrl();
  return baseUrl === null ? null : createApiClient({ baseUrl, fetch: uncached(timedFetch()) });
}

/**
 * The report without an account, with the address of `page` filled in. An
 * installed app without the web app's address writes the hub's instead:
 * the form there reads only what follows it.
 */
export function openReportHref(page: Href): Href {
  const address = webAddress(page) ?? webAddress(page, publicHubUrl() ?? undefined);
  return address === null ? OPEN_REPORT_PATH : { pathname: OPEN_REPORT_PATH, params: { address } };
}

/** Whether the hub keeps from people without an account what a read without one asked for. */
const closed = (error: ApiError) => error.kind === "problem" && error.is("sign_in_required");

/** Whether people without an account get no post or page here, or null when the hub does not say. */
export async function isClosedToVisitors(
  content: { post: string } | { handle: string },
  signal: AbortSignal,
): Promise<boolean | null> {
  const hub = openHub();
  if (hub === null) return null;
  const read =
    "post" in content
      ? await hub.get("/posts/{post_id}", { path: { post_id: content.post }, signal })
      : await hub.get("/profiles/{handle}", { path: { handle: content.handle }, signal });
  return read.ok ? false : closed(read.error) ? true : null;
}

const NO_HUB = { ok: false, problem: { kind: "unexpected" } } as const;

/**
 * What an address reports without an account: not a request to work together,
 * which only its two sides know, and no messages, which only those have who
 * got them.
 */
export type Addressed = Exclude<Subject, { kind: "request" | "messages" }>;

/** The content the address of one of the app's pages names, or null. */
export function namedBy(
  address: string,
): Exclude<Addressed, { kind: "profile" }> | { kind: "handle"; handle: string } | null {
  let url: URL;
  try {
    url = new URL(address.trim());
  } catch {
    return null;
  }
  // An installed app does not know the address its hub's website has.
  if (Platform.OS === "web" && url.host !== location.host) return null;
  const [, page, id = "", ...more] = url.pathname.split("/");
  const [comment, ...others] = url.searchParams.getAll("comment");
  if (!/^https?:$/.test(url.protocol) || more.join("") !== "" || others.length > 0) return null;
  if (page === "u") {
    const handle = handleOf(id);
    return checkHandle(handle) === null ? { kind: "handle", handle } : null;
  }
  if (page === "organisation-page" && isAccountId(id)) {
    return { kind: "organisation", organisation: id };
  }
  if (page === "project-page" && isAccountId(id)) return { kind: "project", project: id };
  if (page === "account-stories") {
    const [story = "", ...more] = url.searchParams.getAll("story");
    return isPostId(story) && more.length === 0 ? { kind: "story", story } : null;
  }
  if (!["post-comments", "likes", "report"].includes(page ?? "") || !isPostId(id)) return null;
  if (comment === undefined) return { kind: "post", post: id };
  return isPostId(comment) ? { kind: "comment", post: id, comment } : null;
}

/**
 * What `address` names, or null when that is nothing the hub publishes. No
 * route reads a comment, a story or the page of an organisation or a project
 * for a stranger by its id, so for those the hub says so when it gets the
 * report. A post its author shows to signed-in people only can be
 * reported too, by its id. A profile cannot: a report names the account, and
 * the hub does not say which one it is.
 */
export async function findContent(address: string): Promise<Outcome<Addressed | null>> {
  const named = namedBy(address);
  if (named === null) return { ok: true, value: named };
  if (named.kind !== "handle" && named.kind !== "post" && named.kind !== "comment") {
    return { ok: true, value: named };
  }
  const hub = openHub();
  if (hub === null) return NO_HUB;
  if (named.kind === "handle") {
    const read = await hub.get("/profiles/{handle}", { path: { handle: named.handle } });
    if (read.ok) return { ok: true, value: { kind: "profile", account: read.data.account } };
    return closed(read.error)
      ? { ok: false, problem: { kind: "signed_in_only" } }
      : nothing(read.error);
  }
  const read = await hub.get("/posts/{post_id}", { path: { post_id: named.post } });
  return read.ok || closed(read.error) ? { ok: true, value: named } : nothing(read.error);
}

/** The secret of one report: the hub answers a repeat with it as it answered the first. */
export function newRequestId(): string {
  const bytes = globalThis.crypto.getRandomValues(new Uint8Array(32));
  return [...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

export async function sendOpenReport(
  report: NewReport,
  requestId: string,
): Promise<Outcome<ReportReceipt>> {
  const hub = openHub();
  if (hub === null) return NO_HUB;
  const answer = await hub.post("/moderation/open-reports", {
    body: { ...report, request_id: requestId },
  });
  if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "report") };
  // Nobody is told that a report arrived by an answer without its code.
  const { code, received_at }: { code?: unknown; received_at: unknown } = answer.data;
  return typeof code === "string" && Number.isSafeInteger(received_at)
    ? { ok: true, value: { ...answer.data, repeat: false } }
    : { ok: false, problem: { kind: "server" } };
}

/** A report as the hub answered it for `code`, which is kept to complain with. */
export type CodedReport = { readonly code: string; readonly entry: ReportEntry };

/** The report `typed` is the code of, or null when it is no report's. */
export async function readOpenReport(typed: string): Promise<Outcome<CodedReport | null>> {
  const code = typed.toLowerCase().replace(/[\s-]/g, "");
  if (!/^[0-9a-f]{32}$/.test(code)) return { ok: true, value: null };
  const hub = openHub();
  if (hub === null) return NO_HUB;
  const answer = await hub.post("/moderation/open-reports/state", { body: { code } });
  if (!answer.ok) return nothing(answer.error);
  const { reports, comment_reports, story_reports, profile_reports } = answer.data;
  // A hub from before reports of organisations or of projects sends no such list.
  const ofOrganisations: readonly OwnReport[] = answer.data.organisation_reports ?? [];
  const ofProjects: readonly OwnReport[] = answer.data.project_reports ?? [];
  const [report] = [
    ...reports,
    ...comment_reports,
    ...story_reports,
    ...profile_reports,
    ...ofOrganisations,
    ...ofProjects,
  ];
  return report === undefined
    ? { ok: false, problem: { kind: "server" } }
    : { ok: true, value: { code, entry: { id: report.report_id, report } } };
}

/**
 * Complains about the decision on the report of `code`. The hub answers a
 * repeat with the first complaint, so sending it again after a lost answer
 * changes nothing.
 */
export async function sendOpenComplaint(
  code: string,
  explanation: string,
): Promise<Outcome<ComplaintReceived>> {
  const hub = openHub();
  if (hub === null) return NO_HUB;
  const body = { code, explanation };
  return complaintOutcome(await hub.post("/moderation/open-reports/complaint", { body }));
}
