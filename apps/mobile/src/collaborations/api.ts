// The requests of the collaborations module, one signed request a call
// (crates/modules/collaborations/README.md).

import type { ApiClient, components } from "@whitespace/api-client";
import type {
  PostBlock,
  TermsRead,
  TermsSide,
  TermsVersion,
  VerifiedFigures,
  VerifiedStory,
} from "@whitespace/crypto";
import { isPageId } from "../members/api";
import type { Outcome, Post, StoryContent } from "../session/controller";
import { type Problem, problemOf } from "../session/problems";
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
/** Where the parts of the terms that hold stand, each with its drafts, the newest first. */
export type PartsStand = components["schemas"]["CollaborationParts"];
/** Where the money of a part with a price is. `returned`: it went back, or is about to, and the part is over. */
export type PartMoney = components["schemas"]["CollaborationMoney"];
/** What the side that paid for a part has against it, what the other side says, and what staff decided. */
export type PartObjection = components["schemas"]["CollaborationObjection"];
/** Where a partnership stands, with its paid months, the newest first. */
export type Partnership = components["schemas"]["CollaborationPartnership"];
/** A paid month of one, with what its author published for it. */
export type PartnershipMonth = components["schemas"]["CollaborationMonth"];
/** One draft of a part, without its content. */
export type PartDraft = components["schemas"]["CollaborationDraft"];
/** Which draft to read, and the side that delivers it. All three in hex. */
export type DraftToRead = Readonly<Record<"request" | "draft" | "author", string>>;
/** The files of a draft that verified, which the next draft of the part can name without an upload. */
export type HeldFiles = {
  /** The provider that holds them for as long as the hub keeps the draft. Empty if none has them any more. */
  readonly provider: string;
  /** For whom an upload beside them counts, as `MediaStoryResumable` has it. */
  readonly signer: string;
  /** What its author signed of each. */
  readonly blocks: readonly (Pick<PostBlock, "imageOriginal" | "aspectRatio"> &
    Partial<Pick<PostBlock, "recordingOriginal" | "recordingSize" | "durationMs">>)[];
};
type Playable = {
  /** Whether this device verified what plays each video and sound of a draft. */
  readonly playable: boolean;
  /** `null` for a draft without files. */
  readonly held: HeldFiles | null;
};
/**
 * What a draft shows, once this device verified that `author` signed it, with
 * the exact post that goes public. Its time is when the hub received it.
 */
export type DraftRead =
  | (Extract<Post, { kind: "text" }> & { readonly envelope: string } & Playable)
  | (Playable & {
      readonly id: string;
      readonly kind: "story";
      /** What it shows, or `null` if this version cannot show it. */
      readonly content: StoryContent | null;
      /** The story as it verified, which the one that runs repeats. */
      readonly shows: VerifiedStory;
    })
  | Extract<Post, { kind: "unverified" }>;
/** A draft that verified. */
export type ApprovedDraft = Exclude<DraftRead, { kind: "unverified" }>;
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
  /** Where the parts stand, by the hub's word. The words of each are in the terms. */
  readParts(request: string): Promise<Outcome<PartsStand>>;
  /**
   * Takes back what the own side paid for the part at `part` of the version
   * that holds, because it did not come. The part is over then. Doing it twice
   * is safe.
   */
  takeBackMoney(request: string, version: number, part: number): Promise<Outcome<null>>;
  /**
   * Objects to the part that the hub calls `part`, for which the own side paid.
   * Nothing takes it back. The same words twice are safe.
   */
  objectToPart(request: string, part: string, text: string): Promise<Outcome<null>>;
  /** Answers the objection of the other side, once. The same words twice are safe. */
  answerObjection(request: string, part: string, text: string): Promise<Outcome<null>>;
  /** Where the partnership stands whose terms hold. The fee and what a month owes are in the terms. */
  readPartnership(request: string): Promise<Outcome<Partnership>>;
  /** Ends it with the paid month. Doing it twice is safe. */
  endPartnership(request: string): Promise<Outcome<null>>;
  /** Confirms a month that is over, for which the own side paid. Its money goes out. Doing it twice is safe. */
  confirmMonth(request: string, month: string): Promise<Outcome<null>>;
  /** Whether the own page names the other side while a paid month runs. Doing it twice is safe. */
  showPartnership(request: string, shown: boolean): Promise<Outcome<null>>;
  /** What one draft shows, checked on this device. A draft that is live has no content here. */
  readDraft(draft: DraftToRead): Promise<Outcome<DraftRead>>;
  /** Approves exactly this draft of the other side. Doing it twice is safe. */
  approveDraft(request: string, draft: string): Promise<Outcome<null>>;
  /** Asks the other side for changes, with what to change. The same words twice are safe. */
  askForChanges(request: string, draft: string, note: string): Promise<Outcome<null>>;
  /**
   * Publishes an own draft that the other side approved: the post unchanged,
   * or a story that shows the same. Doing it twice is safe.
   */
  publishDraft(request: string, draft: ApprovedDraft): Promise<Outcome<null>>;
  /**
   * Shows the other side the likes and views of an own part that is public, as
   * the hub counts them now. Nothing takes that back. Doing it twice is safe.
   */
  shareFigures(request: string, draft: string): Promise<Outcome<null>>;
  /** Accepts or declines a received request. Doing the same twice is safe. */
  answerRequest(id: string, answer: "accept" | "decline"): Promise<Outcome<null>>;
  /** Takes back a sent request. Doing it twice is safe. */
  takeBackRequest(id: string): Promise<Outcome<null>>;
}

/** The figures of a part as the hub signed them, in base64url. The ids are in hex. */
export type FiguresToVerify = Readonly<Record<"draft" | "author" | "record", string>>;

/** Both in hex. */
export type PaidPartnership = Readonly<Record<"request" | "payer", string>>;

/** For how many seconds after its payment a month can still be the newest: it runs a month, and the next charge waits two weeks. */
const PAID_LATELY = 50 * 86_400;

/** What the account does for itself. */
export interface OwnCollaborationsApi extends CollaborationsApi {
  /**
   * The numbers in a record of the draft that `author` delivered, or `null` if
   * this device cannot verify it. The terms, read before, bring the hub's keys.
   */
  verifyFigures(figures: FiguresToVerify): VerifiedFigures | null;
  /** The messages about a request, for somebody who belongs to them on either side, or would without hiding the membership. */
  readThread(request: string): Promise<Outcome<CollaborationThread>>;
  /**
   * The partnerships of which the account got a month paid lately, by their
   * request, with the organisation that paid. None while the hub takes no
   * payments.
   */
  readPaidPartnerships(): Promise<Outcome<readonly PaidPartnership[]>>;
  /** With whom the page of `account` shows partnerships, at most 20 ids. */
  readPartners(account: string): Promise<Outcome<readonly string[]>>;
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

/** Reads and signs with the keys the session holds. */
type Held = {
  verifyFigures(figures: FiguresToVerify): VerifiedFigures | null;
  readDraft(draft: DraftToRead, organisation: string | null): Promise<Outcome<DraftRead>>;
  /** Signs and publishes a story that shows the same as the approved draft `story`. */
  publishStory(story: VerifiedStory, organisation: string | null): Promise<Outcome<null>>;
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

/** `sent`, with `problem` in place of the refusal `code`, whose own words fit something else. */
const instead = (sent: Outcome<null>, code: string, problem: Problem): Outcome<null> =>
  !sent.ok && sent.problem.kind === "collaboration" && sent.problem.code === code
    ? { ok: false, problem }
    : sent;
// The hub answers `not_reachable` also of terms that nobody can sign.
const draftUnreachable = { kind: "collaboration", code: "draft_not_reachable" } as const;
const figuresUnreachable = { kind: "collaboration", code: "figures_not_reachable" } as const;
const monthMoneyAway = { kind: "collaboration", code: "month_money_away" } as const;
const mentionRefused = {
  ok: false,
  problem: { kind: "collaboration", code: "story_mention_refused" },
} as const;

export function collaborationsApi(hub: ApiClient, held: Held): OwnCollaborationsApi {
  const own = sideApi(hub, held, null);
  return {
    ...own,
    verifyFigures: held.verifyFigures,
    readThread: async (id) => {
      const gone = { kind: "collaboration", code: "not_in_thread" } as const;
      if (!isPageId(id)) return { ok: false, problem: gone };
      const answer = await hub.get("/collaborations/requests/{id}/thread", { path: { id } });
      if (answer.ok) return { ok: true, value: answer.data };
      const { problem } = failed(answer);
      const missing = problem.kind === "collaboration" && problem.code === "request_not_found";
      return { ok: false, problem: missing ? gone : problem };
    },
    readPaidPartnerships: async () => {
      const answer = await hub.get("/payments/parts", { query: { limit: 100 } });
      if (!answer.ok) {
        const isOff = answer.error.kind === "problem" && answer.error.is("payments_off");
        return isOff ? { ok: true, value: [] } : failed(answer);
      }
      const since = Date.now() / 1000 - PAID_LATELY;
      const payers = new Map<string, string>();
      for (const { is_month, pays, other, request, paid_at } of answer.data.payments)
        if (is_month && !pays && other != null && (paid_at ?? 0) > since)
          payers.set(request, other);
      return { ok: true, value: [...payers].map(([request, payer]) => ({ request, payer })) };
    },
    readPartners: async (account) => {
      const answer = await hub.get("/collaborations/partnerships/{account}", { path: { account } });
      return answer.ok ? { ok: true, value: answer.data.accounts } : failed(answer);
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
  const readParts = async (id: string): Promise<Outcome<PartsStand>> => {
    const answer = await hub.get("/collaborations/requests/{id}/parts", { path: { id }, query });
    return answer.ok ? { ok: true, value: answer.data } : failed(answer);
  };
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
      return instead(sent, "not_reachable", { kind: "collaboration", code: "cannot_ask" });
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
    readParts,
    takeBackMoney: async (id, number, part) => {
      const body = { number, part };
      const path = "/collaborations/requests/{id}/parts/return";
      return done(await hub.post(path, { path: { id }, query, body }));
    },
    objectToPart: async (id, part, text) => {
      const [path, body] = [{ id }, { part, text }];
      return done(
        await hub.post("/collaborations/requests/{id}/objections", { path, query, body }),
      );
    },
    answerObjection: async (id, part, text) => {
      const [path, body] = [{ id }, { part, text }];
      return done(
        await hub.post("/collaborations/requests/{id}/objections/answer", { path, query, body }),
      );
    },
    readPartnership: async (id) => {
      const path = "/collaborations/requests/{id}/partnership";
      const answer = await hub.get(path, { path: { id }, query });
      return answer.ok ? { ok: true, value: answer.data } : failed(answer);
    },
    endPartnership: async (id) => {
      const path = "/collaborations/requests/{id}/partnership/end";
      return done(await hub.post(path, { path: { id }, query }));
    },
    confirmMonth: async (id, month) => {
      const path = "/collaborations/requests/{id}/partnership/confirm";
      const sent = done(await hub.post(path, { path: { id }, query, body: { month } }));
      // The words for these codes are those of a part.
      const codes = ["part_not_paid", "part_disputed", "part_objected"];
      return codes.reduce((answer, code) => instead(answer, code, monthMoneyAway), sent);
    },
    showPartnership: async (id, shown) => {
      const path = "/collaborations/requests/{id}/partnership/page";
      return done(await hub.put(path, { path: { id }, query, body: { shown } }));
    },
    readDraft: (draft) => held.readDraft(draft, organisation),
    approveDraft: async (id, draft) => {
      const path = { id, draft };
      const sent = await hub.post("/collaborations/requests/{id}/drafts/{draft}/approval", {
        path,
        query,
      });
      return instead(done(sent), "not_reachable", draftUnreachable);
    },
    askForChanges: async (id, draft, note) => {
      const path = { id, draft };
      const sent = await hub.post("/collaborations/requests/{id}/drafts/{draft}/changes", {
        path,
        query,
        body: { note },
      });
      return instead(done(sent), "not_reachable", draftUnreachable);
    },
    publishDraft: async (request, draft) => {
      if (draft.kind === "text") {
        const path = { post_id: draft.id };
        const body = { post: draft.envelope };
        const sent = done(await hub.put("/posts/{post_id}", { path, body }));
        return instead(sent, "page_not_public", { kind: "voice", why: "not_public" });
      }
      const answer = await held.publishStory(draft.shows, organisation);
      // The words of the composer say to publish again without the name, which nobody approved.
      const sent =
        !answer.ok && answer.problem.kind === "mention_refused" ? mentionRefused : answer;
      if (sent.ok || sent.problem.kind !== "collaboration") return sent;
      // An earlier try whose answer was lost may have published it.
      const parts = await readParts(request);
      const drafts = parts.ok ? parts.value.parts.flatMap((part) => part.drafts) : [];
      const isLive = drafts.some(({ id, live_at }) => id === draft.id && live_at != null);
      return isLive ? { ok: true, value: null } : sent;
    },
    shareFigures: async (id, draft) => {
      const path = { id, draft };
      const sent = done(
        await hub.post("/collaborations/requests/{id}/drafts/{draft}/figures", { path, query }),
      );
      const gone = { kind: "collaboration", code: "part_post_gone" } as const;
      return instead(instead(sent, "not_reachable", figuresUnreachable), "post_not_found", gone);
    },
    answerRequest: async (id, answer) =>
      done(await hub.post(`/collaborations/requests/{id}/${answer}`, { path: { id }, query })),
    takeBackRequest: async (id) =>
      done(await hub.delete("/collaborations/requests/{id}", { path: { id }, query })),
  };
}
