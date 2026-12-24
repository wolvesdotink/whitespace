// The requests to work together of the memory API. The hub's rules on who may
// do what are not here; a test queues the refusal it wants to see.

import type { TermsRead, TermsSignatureState } from "@whitespace/crypto";
import type {
  CollaborationRequest,
  CollaborationsApi,
  EndedRequest,
  RequestList,
  RequestsFrom,
} from "../collaborations/api";
import type { Outcome } from "../session/controller";

export function memoryCollaborations(
  lists: Record<RequestList, CollaborationRequest[]> & { ended?: readonly EndedRequest[] },
  terms: Map<string, TermsRead>,
  hub: {
    readonly requests: string[];
    readonly queued: <T>(method: keyof CollaborationsApi) => Promise<Outcome<T>> | undefined;
    readonly page: <T>(
      items: readonly T[],
      cursor: string | null,
    ) => { items: T[]; nextCursor: string | null };
  },
): CollaborationsApi {
  let requestsFrom: RequestsFrom = "verified_organisations";
  /** Changes what the hub stores, also when only its answer is lost. */
  const write = async (
    method: keyof CollaborationsApi,
    request: string,
    apply: () => void,
  ): Promise<Outcome<null>> => {
    hub.requests.push(request);
    const answer = await hub.queued<null>(method);
    if (answer?.ok === false && answer.problem.kind !== "unreachable") return answer;
    apply();
    return answer ?? { ok: true, value: null };
  };
  return {
    readRequestsFrom: async () => {
      hub.requests.push("GET /collaborations/requests-from");
      return (
        (await hub.queued<RequestsFrom>("readRequestsFrom")) ?? { ok: true, value: requestsFrom }
      );
    },
    setRequestsFrom: async (from) => {
      const saved = await write(
        "setRequestsFrom",
        `PUT /collaborations/requests-from ${from}`,
        () => {
          requestsFrom = from;
        },
      );
      return saved.ok ? { ok: true, value: from } : saved;
    },
    readMayAsk: async (account) => {
      hub.requests.push(`GET /collaborations/reach/${account}`);
      return (await hub.queued<boolean>("readMayAsk")) ?? { ok: true, value: false };
    },
    sendRequest: ({ account, title, brief, creationKey }) =>
      write("sendRequest", `POST /collaborations/requests ${account} ${creationKey}`, () => {
        if (lists.sent.some(({ id }) => id === creationKey)) return;
        const sent_at = 1_800_000_000;
        const times = { sent_at, expires_at: sent_at + 30 * 86_400 };
        const made = { id: creationKey, account, title, brief, state: "open", ...times } as const;
        lists.sent = [made, ...lists.sent];
      }),
    readRequests: async (list, cursor) => {
      hub.requests.push(`GET /collaborations/requests/${list}`);
      const answer =
        await hub.queued<ReturnType<typeof hub.page<CollaborationRequest>>>("readRequests");
      return answer ?? { ok: true, value: hub.page(lists[list], cursor) };
    },
    readEndedRequests: async (cursor) => {
      hub.requests.push("GET /collaborations/requests/ended");
      const answer =
        await hub.queued<ReturnType<typeof hub.page<EndedRequest>>>("readEndedRequests");
      return answer ?? { ok: true, value: hub.page(lists.ended ?? [], cursor) };
    },
    readTerms: async (request) => {
      hub.requests.push(`GET /collaborations/requests/${request}/terms`);
      const value = terms.get(request);
      const gone = { kind: "collaboration", code: "request_not_found" } as const;
      return (
        (await hub.queued<TermsRead>("readTerms")) ??
        (value === undefined ? { ok: false, problem: gone } : { ok: true, value })
      );
    },
    writeTerms: (request, input) =>
      write("writeTerms", `POST /collaborations/requests/${request}/terms ${input.number}`, () => {
        const read = terms.get(request);
        if (read === undefined || read.versions.some(({ number }) => number === input.number))
          return;
        const { number, note, title, agreed, owner } = input;
        const words = {
          termsIdText: "",
          requestText: request,
          number,
          accounts: { first: "b".repeat(32), second: "a".repeat(32) },
          owner,
          answerDays: input.answer_days,
          changeRounds: input.change_rounds,
          publicDays: input.public_days,
          sharesFigures: input.shares_figures,
          title,
          agreed,
          parts: input.parts.map(({ last_day: lastDay, ...part }) => ({ ...part, lastDay })),
        };
        const version = {
          number,
          writtenBy: read.side,
          writtenAt: 1_800_000_000,
          note,
          terms: words,
          bytes: new Uint8Array(),
          signatures: { first: "missing", second: "missing" },
        } as const;
        terms.set(request, { ...read, versions: [version, ...read.versions] });
      }),
    signTerms: (request, side, { number }) =>
      write("signTerms", `POST /collaborations/requests/${request}/signatures ${number}`, () => {
        const read = terms.get(request);
        if (read === undefined) return;
        const signed: TermsSignatureState = "verified";
        const versions = read.versions.map((version) =>
          version.number === number
            ? { ...version, signatures: { ...version.signatures, [side]: signed } }
            : version,
        );
        const holds = versions.find(
          ({ signatures: s }) => s.first === signed && s.second === signed,
        );
        const project = read.project ?? (holds === undefined ? null : "d".repeat(32));
        terms.set(request, { ...read, versions, holds: holds?.number ?? null, project });
      }),
    answerRequest: (id, answer) =>
      write("answerRequest", `POST /collaborations/requests/${id}/${answer}`, () => {
        const state = answer === "accept" ? "accepted" : "declined";
        lists.received = lists.received.map((item) => (item.id === id ? { ...item, state } : item));
      }),
    takeBackRequest: (id) =>
      write("takeBackRequest", `DELETE /collaborations/requests/${id}`, () => {
        lists.sent = lists.sent.filter((item) => item.id !== id);
      }),
  };
}
