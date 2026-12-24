// The requests of the collaborations module, one signed request a call
// (crates/modules/collaborations/README.md).

import type { ApiClient, components } from "@whitespace/api-client";
import type { TermsRead, TermsSide, TermsVersion } from "@whitespace/crypto";
import { isPageId } from "../members/api";
import type { Outcome } from "../session/controller";
import { problemOf } from "../session/problems";
import type { Page } from "../state/pagedList";

/** A request as the hub shows it to either side. */
export type CollaborationRequest = components["schemas"]["CollaborationRequest"];
/** A request to the account that it can answer no more. The hub says neither why nor since when. */
export type EndedRequest = components["schemas"]["EndedCollaborationRequest"];
/** What a side writes as a version of the terms. */
export type TermsInput = components["schemas"]["CollaborationTermsInput"];
/** Who may ask an account to work together. */
export type RequestsFrom = components["schemas"]["RequestsFrom"];
/** What a person writes to ask `account`. The creation key names the request. */
export type NewRequest = Readonly<Record<"account" | "title" | "brief" | "creationKey", string>>;
/** The two lists of an account. */
export type RequestList = "received" | "sent";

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
  /** Accepts or declines a received request. Doing the same twice is safe. */
  answerRequest(id: string, answer: "accept" | "decline"): Promise<Outcome<null>>;
  /** Takes back a sent request. Doing it twice is safe. */
  takeBackRequest(id: string): Promise<Outcome<null>>;
}

type Failure = { readonly ok: false; readonly error: Parameters<typeof problemOf>[0] };

const failed = ({ error }: Failure) =>
  ({ ok: false, problem: problemOf(error, "collaboration") }) as const;
const done = (answer: { readonly ok: true } | Failure): Outcome<null> =>
  answer.ok ? { ok: true, value: null } : failed(answer);

/** `held` reads and signs terms with the keys the session holds. */
export function collaborationsApi(
  hub: ApiClient,
  held: Pick<CollaborationsApi, "readTerms" | "signTerms">,
): CollaborationsApi {
  return {
    readRequestsFrom: async () => {
      const answer = await hub.get("/collaborations/requests-from");
      return answer.ok ? { ok: true, value: answer.data.requests_from } : failed(answer);
    },
    setRequestsFrom: async (from) => {
      const body = { requests_from: from };
      const answer = await hub.put("/collaborations/requests-from", { body });
      return answer.ok ? { ok: true, value: from } : failed(answer);
    },
    readMayAsk: async (account) => {
      const answer = await hub.get("/collaborations/reach/{account}", { path: { account } });
      return answer.ok ? { ok: true, value: answer.data.reachable } : failed(answer);
    },
    sendRequest: async ({ creationKey, ...words }) => {
      const body = { ...words, creation_key: creationKey };
      const sent = done(await hub.post("/collaborations/requests", { body }));
      const refused = !sent.ok && sent.problem.kind === "collaboration" && sent.problem.code;
      // The hub says the same of terms that nobody can sign.
      return refused === "not_reachable"
        ? { ok: false, problem: { kind: "collaboration", code: "cannot_ask" } }
        : sent;
    },
    readRequests: async (list, cursor) => {
      const answer = await hub.get(`/collaborations/requests/${list}`, {
        query: cursor === null ? {} : { cursor },
      });
      if (!answer.ok) return failed(answer);
      const { requests, next_cursor } = answer.data;
      return { ok: true, value: { items: requests, nextCursor: next_cursor ?? null } };
    },
    readEndedRequests: async (cursor) => {
      const answer = await hub.get("/collaborations/requests/ended", {
        query: cursor === null ? {} : { cursor },
      });
      if (!answer.ok) return failed(answer);
      const { requests, next_cursor } = answer.data;
      return { ok: true, value: { items: requests, nextCursor: next_cursor ?? null } };
    },
    writeTerms: async (id, body) =>
      done(await hub.post("/collaborations/requests/{id}/terms", { path: { id }, body })),
    signTerms: held.signTerms,
    readTerms: async (request) =>
      isPageId(request)
        ? held.readTerms(request)
        : { ok: false, problem: { kind: "collaboration", code: "request_not_found" } },
    answerRequest: async (id, answer) =>
      done(await hub.post(`/collaborations/requests/{id}/${answer}`, { path: { id } })),
    takeBackRequest: async (id) =>
      done(await hub.delete("/collaborations/requests/{id}", { path: { id } })),
  };
}
