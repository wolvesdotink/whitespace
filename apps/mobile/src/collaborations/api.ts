// The requests of the collaborations module, one signed request a call
// (crates/modules/collaborations/README.md).

import type { ApiClient, components } from "@whitespace/api-client";
import type { TermsRead, TermsSide, TermsVersion } from "@whitespace/crypto";
import { isPageId } from "../members/api";
import type { Outcome } from "../session/controller";
import { problemOf } from "../session/problems";
import type { Page } from "../state/pagedList";
import type { DirectoryPerson, DirectoryWords, OwnDirectoryEntry, Wanted } from "./directory";

/** A request as the hub shows it to either side. */
export type CollaborationRequest = components["schemas"]["CollaborationRequest"];
/** A request to the account that it can answer no more. The hub says neither why nor since when. */
export type EndedRequest = components["schemas"]["EndedCollaborationRequest"];
/** Who belongs to the messages about a request, and the group that carries them. */
export type CollaborationThread = components["schemas"]["CollaborationThread"];
/** What a side writes as a version of the terms. */
export type TermsInput = components["schemas"]["CollaborationTermsInput"];
/** Who may ask an account to work together. */
export type RequestsFrom = components["schemas"]["RequestsFrom"];
/** Which numbers of the side that asks go with a request. The hub counts when it takes the request. */
export type FiguresChoice = { readonly followers: boolean; readonly postIds: readonly string[] };
/** What a person writes to ask `account`. The creation key names the request. */
export type NewRequest = Readonly<Record<"account" | "title" | "brief" | "creationKey", string>> & {
  readonly figures: FiguresChoice;
};
/** The two lists of an account. */
export type RequestList = "received" | "sent";

/** What one side does: the account, or an organisation of which it is an owner or admin. */
export interface CollaborationsApi {
  /** Who may ask the account. */
  readRequestsFrom(): Promise<Outcome<RequestsFrom>>;
  /** Answers what the hub holds now. Doing it twice is safe. */
  setRequestsFrom(from: RequestsFrom): Promise<Outcome<RequestsFrom>>;
  /** Whether the account may send `account` a request, whatever became of earlier ones. */
  readMayAsk(account: string): Promise<Outcome<boolean>>;
  /**
   * Asks an account to work together. The same creation key sends the same
   * request, so doing it twice is safe.
   */
  sendRequest(request: NewRequest): Promise<Outcome<null>>;
  /** One page of the requests the account received or sent, newest first. */
  readRequests(
    list: RequestList,
    cursor: string | null,
  ): Promise<Outcome<Page<CollaborationRequest>>>;
  /** One page of the requests to the account that ended, to read and to report. */
  readEndedRequests(cursor: string | null): Promise<Outcome<Page<EndedRequest>>>;
  /** The terms of an accepted request, each signature checked on this device. */
  readTerms(request: string): Promise<Outcome<TermsRead>>;
  /**
   * Writes a new version. If somebody wrote one under that number before, it
   * is `terms_changed`. Writing the same twice is safe.
   */
  writeTerms(request: string, terms: TermsInput): Promise<Outcome<null>>;
  /**
   * Signs the version that the screen shows, with the key of this device, for
   * the side that reads. A newer version is `terms_changed`, and nothing is
   * signed. Doing it twice is safe.
   */
  signTerms(request: string, side: TermsSide, version: TermsVersion): Promise<Outcome<null>>;
  /**
   * Adds a member of the organisation to the messages about a request, or takes
   * out one that it added. With the own account: says that a person who hides
   * the membership takes part, or no more. Doing it twice is safe.
   */
  nameForThread(request: string, account: string, belongs: boolean): Promise<Outcome<null>>;
  /** Accepts or declines a received request. Doing the same twice is safe. */
  answerRequest(id: string, answer: "accept" | "decline"): Promise<Outcome<null>>;
  /** Takes back a sent request. Doing it twice is safe. */
  takeBackRequest(id: string): Promise<Outcome<null>>;
}

/** What the account does for itself. */
export interface OwnCollaborationsApi extends CollaborationsApi {
  /** The messages about a request, for somebody who belongs to them on either side, or would without hiding the membership. */
  readThread(request: string): Promise<Outcome<CollaborationThread>>;
  /** What it does for `organisation` (hex), or with `null` for itself. */
  of(organisation: string | null): CollaborationsApi;
  /** One page of the people open to work together, as the hub orders them today. */
  readDirectory(wanted: Wanted, cursor: string | null): Promise<Outcome<Page<DirectoryPerson>>>;
  /** What the account says there, and the band that others read or would read. */
  readOwnEntry(): Promise<Outcome<OwnDirectoryEntry>>;
  /** Joins the directory, or changes the entry. Doing it twice is safe. */
  joinDirectory(words: DirectoryWords): Promise<Outcome<null>>;
  /** Leaves the directory. Doing it twice is safe. */
  leaveDirectory(): Promise<Outcome<null>>;
}

/** Reads and signs terms with the keys the session holds. */
type Held = {
  readTerms(request: string, organisation: string | null): Promise<Outcome<TermsRead>>;
  signTerms(
    request: string,
    side: TermsSide,
    version: TermsVersion,
    organisation: string | null,
  ): Promise<Outcome<null>>;
};

type Failure = { readonly ok: false; readonly error: Parameters<typeof problemOf>[0] };

const failed = ({ error }: Failure) =>
  ({ ok: false, problem: problemOf(error, "collaboration") }) as const;
const done = (answer: { readonly ok: true } | Failure): Outcome<null> =>
  answer.ok ? { ok: true, value: null } : failed(answer);

export function collaborationsApi(hub: ApiClient, held: Held): OwnCollaborationsApi {
  const own = sideApi(hub, held, null);
  return {
    ...own,
    readThread: async (id) => {
      const gone = { kind: "collaboration", code: "not_in_thread" } as const;
      if (!isPageId(id)) return { ok: false, problem: gone };
      const answer = await hub.get("/collaborations/requests/{id}/thread", { path: { id } });
      if (answer.ok) return { ok: true, value: answer.data };
      const { problem } = failed(answer);
      const missing = problem.kind === "collaboration" && problem.code === "request_not_found";
      return { ok: false, problem: missing ? gone : problem };
    },
    of: (organisation) => (organisation === null ? own : sideApi(hub, held, organisation)),
    readDirectory: async ({ topic, language, work, band }, cursor) => {
      const query = {
        ...(topic !== null && { topic }),
        ...(language !== null && { language }),
        ...(work !== null && { work }),
        ...(band !== null && { band }),
        ...(cursor !== null && { cursor }),
      };
      const answer = await hub.get("/collaborations/directory", { query });
      if (!answer.ok) return failed(answer);
      const { people, next_cursor } = answer.data;
      return { ok: true, value: { items: people, nextCursor: next_cursor ?? null } };
    },
    readOwnEntry: async () => {
      const answer = await hub.get("/collaborations/directory/entry");
      return answer.ok ? { ok: true, value: answer.data } : failed(answer);
    },
    joinDirectory: async (body) => done(await hub.put("/collaborations/directory/entry", { body })),
    leaveDirectory: async () => done(await hub.delete("/collaborations/directory/entry")),
  };
}

function sideApi(hub: ApiClient, held: Held, organisation: string | null): CollaborationsApi {
  // Signed with the request, so nobody can turn what was done for one side into the other's.
  const query = organisation === null ? {} : { organisation };
  const pageOf = (cursor: string | null) => ({ ...query, ...(cursor !== null && { cursor }) });
  return {
    readRequestsFrom: async () => {
      const answer = await hub.get("/collaborations/requests-from", { query });
      return answer.ok ? { ok: true, value: answer.data.requests_from } : failed(answer);
    },
    setRequestsFrom: async (from) => {
      const body = { requests_from: from };
      const answer = await hub.put("/collaborations/requests-from", { query, body });
      return answer.ok ? { ok: true, value: from } : failed(answer);
    },
    readMayAsk: async (account) => {
      const answer = await hub.get("/collaborations/reach/{account}", {
        path: { account },
        query,
      });
      return answer.ok ? { ok: true, value: answer.data.reachable } : failed(answer);
    },
    sendRequest: async ({ creationKey, figures: { followers, postIds }, ...words }) => {
      const body = {
        ...words,
        ...((followers || postIds.length > 0) && {
          figures: { followers, post_ids: [...postIds] },
        }),
        creation_key: creationKey,
      };
      const sent = done(await hub.post("/collaborations/requests", { query, body }));
      const refused = !sent.ok && sent.problem.kind === "collaboration" && sent.problem.code;
      // The hub says the same of terms that nobody can sign.
      return refused === "not_reachable"
        ? { ok: false, problem: { kind: "collaboration", code: "cannot_ask" } }
        : sent;
    },
    readRequests: async (list, cursor) => {
      const answer = await hub.get(`/collaborations/requests/${list}`, {
        query: pageOf(cursor),
      });
      if (!answer.ok) return failed(answer);
      const { requests, next_cursor } = answer.data;
      return { ok: true, value: { items: requests, nextCursor: next_cursor ?? null } };
    },
    readEndedRequests: async (cursor) => {
      const answer = await hub.get("/collaborations/requests/ended", {
        query: pageOf(cursor),
      });
      if (!answer.ok) return failed(answer);
      const { requests, next_cursor } = answer.data;
      return { ok: true, value: { items: requests, nextCursor: next_cursor ?? null } };
    },
    writeTerms: async (id, body) =>
      done(await hub.post("/collaborations/requests/{id}/terms", { path: { id }, query, body })),
    nameForThread: async (id, account, belongs) => {
      const [path, options] = [
        "/collaborations/requests/{id}/thread/people/{account}",
        { path: { id, account }, query },
      ] as const;
      return done(await (belongs ? hub.put(path, options) : hub.delete(path, options)));
    },
    signTerms: (request, side, version) => held.signTerms(request, side, version, organisation),
    readTerms: async (request) =>
      isPageId(request)
        ? held.readTerms(request, organisation)
        : { ok: false, problem: { kind: "collaboration", code: "request_not_found" } },
    answerRequest: async (id, answer) =>
      done(await hub.post(`/collaborations/requests/{id}/${answer}`, { path: { id }, query })),
    takeBackRequest: async (id) =>
      done(await hub.delete("/collaborations/requests/{id}", { path: { id }, query })),
  };
}
