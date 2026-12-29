// The requests to work together of the memory API. The hub's rules on who may
// do what are not here; a test queues the refusal it wants to see.

import type { TermsRead, TermsSignatureState } from "@whitespace/crypto";
import type {
  CollaborationRequest,
  CollaborationsApi,
  CollaborationThread,
  DraftRead,
  EndedRequest,
  OwnCollaborationsApi,
  PartDraft,
  Partnership,
  PartsStand,
  RequestList,
  RequestsFrom,
} from "../collaborations/api";
import type {
  DirectoryPerson,
  DirectoryWords,
  OwnDirectoryEntry,
} from "../collaborations/directory";
import type { Outcome } from "../session/controller";

type Lists = Record<RequestList, CollaborationRequest[]> & { ended?: readonly EndedRequest[] };
/** The lists of the own account, and by id those of the organisations it acts for. */
export type StoredRequests = Lists & {
  organisations?: Record<string, Lists>;
  /** The own part of the directory, and who else stands in it. */
  directory?: { own: OwnDirectoryEntry; people: readonly DirectoryPerson[] };
  /** With whom each page shows partnerships, by its account. */
  partners?: Record<string, readonly string[]>;
  /** The messages about each request, by its id. An organisation is the second side. */
  threads?: Threads;
};
/** With the members who hide that they are one. */
type Threads = Record<string, CollaborationThread & { hidden?: readonly string[] }>;

/** What stands under each accepted request, by its id. */
type Accepted = {
  readonly terms: Map<string, TermsRead>;
  readonly parts: ReadonlyMap<string, PartsStand>;
  /** Where each partnership stands, by its request. */
  readonly partnerships?: ReadonlyMap<string, Partnership>;
  /** What each draft shows, by its id. */
  readonly drafts: ReadonlyMap<string, DraftRead>;
};

type Hub = {
  /** The own account. */
  readonly own: string;
  readonly requests: Pick<string[], "push">;
  readonly queued: <T>(
    method: Exclude<keyof OwnCollaborationsApi, "of">,
  ) => Promise<Outcome<T>> | undefined;
  readonly page: <T>(
    items: readonly T[],
    cursor: string | null,
  ) => { items: T[]; nextCursor: string | null };
};

/** A request for an organisation is recorded with ` for <its id>` behind it. */
export function memoryCollaborations(
  stored: StoredRequests,
  accepted: Accepted,
  hub: Hub,
): OwnCollaborationsApi {
  const { threads = {} } = stored;
  let directory = stored.directory ?? { own: { entry: null, band: "under_1000" }, people: [] };
  const setEntry = async (request: string, entry: DirectoryWords | null) => {
    hub.requests.push(request);
    const answer = await hub.queued<null>(entry === null ? "leaveDirectory" : "joinDirectory");
    if (answer?.ok === false) return answer;
    directory = { ...directory, own: { ...directory.own, entry } };
    return { ok: true, value: null } as const;
  };
  const own: OwnCollaborationsApi = {
    ...memorySide(stored, accepted, threads, hub),
    readDirectory: async (wanted, cursor) => {
      const named = Object.entries(wanted).filter(([, value]) => value !== null);
      const query = named.map(([name, value]) => ` ${name}=${value}`).join("");
      hub.requests.push(`GET /collaborations/directory${query}`);
      return { ok: true, value: hub.page(directory.people, cursor) };
    },
    readOwnEntry: async () => {
      hub.requests.push("GET /collaborations/directory/entry");
      return { ok: true, value: directory.own };
    },
    joinDirectory: (words) =>
      setEntry(`PUT /collaborations/directory/entry ${JSON.stringify(words)}`, words),
    leaveDirectory: () => setEntry("DELETE /collaborations/directory/entry", null),
    readThread: async (request) => {
      hub.requests.push(`GET /collaborations/requests/${request}/thread`);
      const value = threads[request];
      const gone = { kind: "collaboration", code: "not_in_thread" } as const;
      return value === undefined ? { ok: false, problem: gone } : { ok: true, value };
    },
    readPaidPartnerships: async () => {
      hub.requests.push("GET /payments/parts");
      const payerOf = (request: string) => {
        const read = accepted.terms.get(request);
        const held = read?.versions.find(({ number }) => number === read.holds)?.terms;
        return held?.payment ? held.accounts[held.payment.payer] : null;
      };
      const paid = [...(accepted.partnerships ?? [])].flatMap(([request, { months }]) => {
        const payer = payerOf(request);
        return payer === null || payer === hub.own || months.length === 0
          ? []
          : [{ request, payer }];
      });
      return (await hub.queued("readPaidPartnerships")) ?? { ok: true, value: paid };
    },
    readPartners: async (account) => {
      hub.requests.push(`GET /collaborations/partnerships/${account}`);
      return (
        (await hub.queued<readonly string[]>("readPartners")) ?? {
          ok: true,
          value: stored.partners?.[account] ?? [],
        }
      );
    },
    // A record verifies here if it names what it is read as.
    verifyFigures: ({ draft, author, record }) => {
      const { of, ...figures } = JSON.parse(record);
      return of === `${author} ${draft}` ? figures : null;
    },
    of: (organisation) => {
      if (organisation === null) return own;
      const push = (request: string) => hub.requests.push(`${request} for ${organisation}`);
      const lists = stored.organisations?.[organisation] ?? { received: [], sent: [] };
      return memorySide(lists, accepted, threads, { ...hub, requests: { push } });
    },
  };
  return own;
}

function memorySide(
  lists: Lists,
  { terms, parts, partnerships = new Map(), drafts }: Accepted,
  threads: Threads,
  hub: Hub,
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
  /** Changes what the hub says of the draft `id`. */
  const stand = (id: string, change: Partial<PartDraft>) => {
    for (const { parts: all } of parts.values())
      for (const part of all)
        part.drafts = part.drafts.map((one) => (one.id === id ? { ...one, ...change } : one));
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
    sendRequest: ({ account, title, brief, figures, creationKey }) =>
      write("sendRequest", `POST /collaborations/requests ${account} ${creationKey}`, () => {
        if (lists.sent.some(({ id }) => id === creationKey)) return;
        const sent_at = 1_800_000_000;
        const times = { sent_at, expires_at: sent_at + 30 * 86_400 };
        // The hub would count: these are what the app asked for.
        const attached = {
          ...(figures.followers && { followers: 2 }),
          posts: figures.postIds.map((post_id) => ({ post_id, likes: 0, views: 0 })),
        };
        const made = { id: creationKey, account, title, brief, state: "open", ...times } as const;
        const chose = figures.followers || figures.postIds.length > 0;
        lists.sent = [{ ...made, ...(chose && { figures: attached }) }, ...lists.sent];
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
          parts: input.parts.map(({ last_day: lastDay, price = null, ...part }) => ({
            ...part,
            lastDay,
            price,
          })),
          payment: input.payer
            ? { payer: input.payer, commissionRate: parts.get(request)?.commission ?? 0 }
            : null,
          monthly: input.monthly
            ? { fee: input.monthly.fee, lastStart: input.monthly.last_start ?? null }
            : null,
        };
        const version = {
          number,
          writtenBy: read.side,
          writtenAt: 1_800_000_000,
          note,
          terms: words,
          bytes: new Uint8Array(),
          signatures: { first: "missing", second: "missing" },
          signers: { first: null, second: null },
          cameBackAt: { first: null, second: null },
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
            ? {
                ...version,
                signatures: { ...version.signatures, [side]: signed },
                signers: { ...version.signers, [side]: "a".repeat(32) },
              }
            : version,
        );
        const holds = versions.find(
          ({ signatures: s }) => s.first === signed && s.second === signed,
        );
        const project = read.project ?? (holds === undefined ? null : "d".repeat(32));
        terms.set(request, { ...read, versions, holds: holds?.number ?? null, project });
      }),
    nameForThread: (request, account, belongs) => {
      const path = `/collaborations/requests/${request}/thread/people/${account}`;
      return write("nameForThread", `${belongs ? "PUT" : "DELETE"} ${path}`, () => {
        const thread = threads[request];
        if (thread === undefined) return;
        const people = thread.people.filter((one) => one.account !== account);
        const waiting = thread.waiting.filter((one) => one !== account);
        const hides = thread.hidden?.includes(account) === true;
        // An admin adds whoever hides, and only they themselves say that they take part.
        const own = account === hub.own;
        if (belongs && (own || !hides)) people.push({ account, side: "second", named: !own });
        else if (hides && (belongs || own)) waiting.push(account);
        const open = people.some(({ side }) => side === "second");
        threads[request] = { ...thread, people, waiting, open };
      });
    },
    readParts: async (request) => {
      hub.requests.push(`GET /collaborations/requests/${request}/parts`);
      const holds = terms.get(request)?.holds ?? null;
      const none = { paid_work_open: false, holds, parts: [] };
      const stand = structuredClone(parts.get(request) ?? none);
      return (await hub.queued<PartsStand>("readParts")) ?? { ok: true, value: stand };
    },
    takeBackMoney: (request, number, at) =>
      write(
        "takeBackMoney",
        `POST /collaborations/requests/${request}/parts/return ${number} ${at}`,
        () => {
          const part = parts.get(request)?.parts[at];
          if (part !== undefined) part.money = "returned";
        },
      ),
    readPartnership: async (request) => {
      hub.requests.push(`GET /collaborations/requests/${request}/partnership`);
      const value = partnerships.get(request);
      const gone = { kind: "collaboration", code: "partnership_not_found" } as const;
      return (
        (await hub.queued<Partnership>("readPartnership")) ??
        (value === undefined
          ? { ok: false, problem: gone }
          : { ok: true, value: structuredClone(value) })
      );
    },
    endPartnership: (request) =>
      write("endPartnership", `POST /collaborations/requests/${request}/partnership/end`, () => {
        const now = partnerships.get(request);
        if (now === undefined) return;
        now.ended_by = terms.get(request)?.side ?? null;
        now.payable = false;
        now.state = now.state === "running" ? "ending" : "over";
      }),
    confirmMonth: (request, id) =>
      write(
        "confirmMonth",
        `POST /collaborations/requests/${request}/partnership/confirm ${id}`,
        () => {
          const month = partnerships.get(request)?.months.find((one) => one.id === id);
          if (month === undefined) return;
          month.money = "released";
          month.confirm_by = null;
        },
      ),
    showPartnership: (request, shown) =>
      write(
        "showPartnership",
        `PUT /collaborations/requests/${request}/partnership/page ${shown}`,
        () => {
          const now = partnerships.get(request);
          if (now !== undefined) now.shown = shown;
        },
      ),
    objectToPart: (request, key, text) =>
      write(
        "objectToPart",
        `POST /collaborations/requests/${request}/objections ${key} ${text}`,
        () => {
          const objected_at = 1_800_000_000;
          const [answer_by, decide_by] = [objected_at + 7 * 86_400, objected_at + 14 * 86_400];
          const month = partnerships.get(request)?.months.find((one) => one.id === key);
          if (month !== undefined) {
            month.money = "objected";
            month.confirm_by = null;
            month.objection = { text, objected_at, answer_by, decide_by };
          }
          const part = parts.get(request)?.parts.find((one) => one.key === key);
          if (part === undefined) return;
          part.money = "objected";
          part.object_until = null;
          part.objection = { text, objected_at, answer_by, decide_by };
          const [draft] = part.drafts;
          if (draft !== undefined && draft.live_at == null)
            stand(draft.id, { answer: "objected", answered_at: objected_at });
        },
      ),
    answerObjection: (request, key, text) =>
      write(
        "answerObjection",
        `POST /collaborations/requests/${request}/objections/answer ${key} ${text}`,
        () => {
          const objection =
            parts.get(request)?.parts.find((one) => one.key === key)?.objection ??
            partnerships.get(request)?.months.find((one) => one.id === key)?.objection;
          if (objection == null) return;
          objection.statement = text;
          objection.stated_at = 1_800_000_000;
        },
      ),
    readDraft: async ({ request, draft, author }) => {
      hub.requests.push(`GET /collaborations/requests/${request}/drafts/${draft} by ${author}`);
      const read = drafts.get(draft);
      const gone = { kind: "collaboration", code: "draft_not_found" } as const;
      return (
        (await hub.queued<DraftRead>("readDraft")) ??
        (read === undefined ? { ok: false, problem: gone } : { ok: true, value: read })
      );
    },
    approveDraft: (request, draft) =>
      write(
        "approveDraft",
        `POST /collaborations/requests/${request}/drafts/${draft}/approval`,
        () => stand(draft, { answer: "approved", answered_at: 1_800_000_000 }),
      ),
    askForChanges: (request, draft, note) =>
      write(
        "askForChanges",
        `POST /collaborations/requests/${request}/drafts/${draft}/changes ${note}`,
        () => stand(draft, { answer: "changes", answered_at: 1_800_000_000, note }),
      ),
    publishDraft: (_, draft) =>
      write(
        "publishDraft",
        draft.kind === "text"
          ? `PUT /posts/${draft.id} ${draft.envelope}`
          : `PUT /stories/ as ${draft.id}`,
        () => stand(draft.id, { live_at: 1_800_000_000 }),
      ),
    // The hub would count: these numbers stand for its own.
    shareFigures: (request, draft) =>
      write(
        "shareFigures",
        `POST /collaborations/requests/${request}/drafts/${draft}/figures`,
        () => {
          const read = terms.get(request);
          const held = read?.versions.find(({ number }) => number === read.holds)?.terms;
          const of = `${read && held?.accounts[read.side]} ${draft}`;
          const takenAt = 1_800_600_000;
          const figures_record = JSON.stringify({ of, likes: 1, views: 1200, takenAt });
          stand(draft, { figures_at: takenAt, figures_record });
        },
      ),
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
