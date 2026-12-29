// The staff routes (crates/modules/staff/README.md, docs/protocol/staff.md)
// over the generated client, signed by a staff key. A `StaffClient` is not an
// `ApiClient`, so it cannot be handed to the account calls of this package,
// and it is made only from a `StaffSigner`, which no account's session gives.

import {
  type ApiClient,
  type ApiError,
  type ApiResult,
  type components,
  createApiClient,
  createOpsClient,
  type FetchFunction,
  type HttpMethod,
  type Operation,
  type OpsClient,
  type opsPaths,
  type PathsWith,
  ReadingPasses,
  type SignatureInput,
} from "@whitespace/api-client";
import { fromBase64, fromHex } from "./bytes.ts";
import { type PublishedComment, verifyComments } from "./comments.ts";
import type { DerivedObject, StaffSigner, VerifiedStory, ViewerState } from "./core.ts";
import { addCertificates, checkWithPins, pinAccounts } from "./directory.ts";
import { type PostRead, verifyGivenPost } from "./post.ts";

/** A staff role, as the hub names it. */
export type StaffRole = components["schemas"]["Role"];

/**
 * The post a case is about, as a moderator reads it: the hub's word on what
 * moderation decisions left of it, `null` without an answer, and the post if
 * it verified as the case's. One that is `gone` reads as `not_found`.
 */
export interface CasePostRead {
  readonly state: components["schemas"]["CasePostState"] | null;
  readonly read: PostRead;
  /** The topic a decision can take off a verified post, the hub's word. */
  readonly topic?: string;
  /** The place a decision can take off a verified post, which its author chose. */
  readonly area?: components["schemas"]["AreaView"];
  /** Set for a verified post with the hub's mark of an advertisement that lacks its author's label. */
  readonly markedAsAd?: true;
  /** The organisation that paid for a verified post, 32 hex digits, the hub's word. */
  readonly paidBy?: string;
  /**
   * What a player may load for each video and recording of a verified post,
   * by the content id of its original: `altered` for a derivation that does
   * not verify, `removed` for one of which the hub delisted a part.
   */
  readonly recordings: ReadonlyMap<string, readonly DerivedObject[] | "altered" | "removed">;
}

/**
 * A post as a curator reads it before they choose it: what everyone reads who
 * is signed in, and why no collection takes a verified one, if so.
 */
export interface CandidateRead {
  readonly read: PostRead;
  readonly unfit?: components["schemas"]["Unfit"];
  readonly topic?: string;
}

/**
 * The comment a case names, as a moderator reads it: the hub's word on who
 * it is served to now, and the comment if it verified as the case's. A
 * comment that is `gone` has no text; one in another state whose answer
 * does not verify is `null`.
 */
export type CaseCommentRead =
  | {
      readonly ok: true;
      readonly state: components["schemas"]["CaseCommentState"];
      readonly comment: PublishedComment | null;
      readonly reason: string | null;
    }
  | { readonly ok: false; readonly error: ApiError };

/**
 * The story a case names, as a moderator reads it: the hub's word on
 * whether it serves the story now and which objects it delisted, and the
 * story if it verified as the case's (`ViewerState.verifyStoryForCase`),
 * which may have ended. `story` is `null` for one that is `gone` and for
 * one that does not verify.
 */
export type CaseStoryRead =
  | {
      readonly ok: true;
      readonly state: components["schemas"]["CaseStoryState"];
      readonly story: VerifiedStory | null;
      /** Whether it has the hub's mark of an advertisement that lacks its author's label. */
      readonly markedAsAd: boolean;
      /** The organisation that paid for it, as for a post. */
      readonly paidBy?: string;
      readonly delisted: readonly string[];
      /** What a player may load for a video story, as for a post. */
      readonly recordings: CasePostRead["recordings"];
    }
  | { readonly ok: false; readonly error: ApiError };

/** The answer of the generated client for one staff route. */
/** An answer of bytes as a `fetch` gives it: a refusal with the hub's status. Throws where none came. */
function responseOf(
  answer: { readonly ok: true; readonly data: Response } | { ok: false; error: ApiError },
): Response {
  if (answer.ok) return answer.data;
  if (answer.error.kind !== "problem") throw answer.error;
  return new Response(null, { status: answer.error.status });
}

type Answer<M extends HttpMethod, P extends PathsWith<M>> = Promise<ApiResult<Operation<P, M>>>;

/** What a staff client is made from. */
interface StaffClientConfig {
  /** The base URL of the hub, or of the operations service, as for `createApiClient`. */
  readonly baseUrl: string;
  readonly signer: StaffSigner;
  readonly fetch?: FetchFunction;
  /** As for `createApiClient`: only for a development hub or service. */
  readonly allowCleartextSigning?: boolean;
}

/** The generated client's configuration for `config`, signing with its `StaffSigner`. */
function clientConfig(config: StaffClientConfig) {
  const { signer } = config;
  return {
    baseUrl: config.baseUrl,
    signer: (input: SignatureInput) => signer.sign(input),
    ...(config.fetch !== undefined && { fetch: config.fetch }),
    ...(config.allowCleartextSigning !== undefined && {
      allowCleartextSigning: config.allowCleartextSigning,
    }),
  };
}

/** What a player may load for each of `derivations`, by its source, as `verify` finds it. */
function recordingsOf(
  derivations: readonly components["schemas"]["DerivationView"][],
  verify: (source: string, derivation: Uint8Array) => readonly DerivedObject[],
): CasePostRead["recordings"] {
  const recordings = new Map<string, readonly DerivedObject[] | "altered" | "removed">();
  for (const { source, derivation, delisted } of derivations) {
    try {
      const objects = verify(source, fromBase64(derivation));
      recordings.set(source, delisted.length > 0 ? "removed" : objects);
    } catch {
      recordings.set(source, delisted.length > 0 ? "removed" : "altered");
    }
  }
  return recordings;
}

function withSignal(signal: AbortSignal | undefined): { signal?: AbortSignal } {
  return signal === undefined ? {} : { signal };
}

/**
 * One call per staff route, each signed by `signer` as a staff request. Every
 * method answers what the generated client answers: `{ ok: true, data }`, or
 * `{ ok: false, error }` with the hub's code, such as `missing_permission`.
 * Staff ids are 32 lowercase hex digits, key ids 64, staff keys the text of
 * `StaffKey.verifyingKeyText`.
 */
export class StaffClient {
  readonly #client: ApiClient;
  /** For the unsigned reads of what a case names, fetched with `GET /staff/reading-pass`. */
  readonly readingPasses = new ReadingPasses(() => this.#client.get("/staff/reading-pass"));

  constructor(config: StaffClientConfig) {
    this.#client = createApiClient(clientConfig(config));
  }

  /** `GET /staff/me`: the signer's staff id, roles and permissions. */
  me(signal?: AbortSignal): Answer<"get", "/staff/me"> {
    return this.#client.get("/staff/me", withSignal(signal));
  }

  /** `GET /staff/members`: every member, revoked ones too. */
  members(signal?: AbortSignal): Answer<"get", "/staff/members"> {
    return this.#client.get("/staff/members", withSignal(signal));
  }

  /**
   * `POST /staff/members`: enrols the holder of `key` with `roles`. A key
   * that is already a current staff key answers its member and changes
   * nothing.
   */
  enrol(
    key: string,
    roles: readonly StaffRole[],
    signal?: AbortSignal,
  ): Answer<"post", "/staff/members"> {
    return this.#client.post("/staff/members", {
      body: { key, roles: [...roles] },
      ...withSignal(signal),
    });
  }

  /** `PUT /staff/members/{staff}/roles`: gives the member exactly `roles`. */
  setRoles(
    staff: string,
    roles: readonly StaffRole[],
    signal?: AbortSignal,
  ): Answer<"put", "/staff/members/{staff}/roles"> {
    return this.#client.put("/staff/members/{staff}/roles", {
      path: { staff },
      body: { roles: [...roles] },
      ...withSignal(signal),
    });
  }

  /** `POST /staff/members/{staff}/keys`: adds a staff key to the member. */
  addKey(
    staff: string,
    key: string,
    signal?: AbortSignal,
  ): Answer<"post", "/staff/members/{staff}/keys"> {
    return this.#client.post("/staff/members/{staff}/keys", {
      path: { staff },
      body: { key },
      ...withSignal(signal),
    });
  }

  /** `DELETE /staff/members/{staff}`: revokes the member with all their keys. */
  revokeMember(staff: string, signal?: AbortSignal): Answer<"delete", "/staff/members/{staff}"> {
    return this.#client.delete("/staff/members/{staff}", {
      path: { staff },
      ...withSignal(signal),
    });
  }

  /** `DELETE /staff/keys/{key_id}`: revokes one staff key. */
  revokeKey(keyId: string, signal?: AbortSignal): Answer<"delete", "/staff/keys/{key_id}"> {
    return this.#client.delete("/staff/keys/{key_id}", {
      path: { key_id: keyId },
      ...withSignal(signal),
    });
  }

  /**
   * `GET /moderation/cases`: a page of the open cases, in the hub's order,
   * after the page whose `next_cursor` is `cursor`, if given.
   */
  cases(cursor?: string, signal?: AbortSignal): Answer<"get", "/moderation/cases"> {
    return this.#client.get("/moderation/cases", {
      ...(cursor !== undefined && { query: { cursor } }),
      ...withSignal(signal),
    });
  }

  /**
   * `GET /moderation/orders`: a page of the orders of authorities, the one
   * entered last first, after the page whose `next_cursor` is `cursor`, if
   * given.
   */
  orders(cursor?: string, signal?: AbortSignal): Answer<"get", "/moderation/orders"> {
    return this.#client.get("/moderation/orders", {
      ...(cursor !== undefined && { query: { cursor } }),
      ...withSignal(signal),
    });
  }

  /**
   * `POST /moderation/orders`: enters an order of an authority against
   * content. The hub answers the same order again with the first, so sending
   * it again after a lost answer changes nothing.
   */
  enterOrder(
    body: components["schemas"]["NewOrder"],
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/orders"> {
    return this.#client.post("/moderation/orders", { body, ...withSignal(signal) });
  }

  /**
   * `POST /moderation/orders/{order_id}/answer`: says that the authority has
   * the answer, or with `notAnOrder` that no authority ordered this, which is
   * for somebody else than who entered it. Said again, it changes nothing.
   */
  answerOrder(
    orderId: string,
    notAnOrder: boolean,
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/orders/{order_id}/answer"> {
    return this.#client.post("/moderation/orders/{order_id}/answer", {
      path: { order_id: orderId },
      body: { not_an_order: notAnOrder },
      ...withSignal(signal),
    });
  }

  /**
   * `POST /moderation/orders/{order_id}/silence`: changes until when the
   * authority forbids to tell the person, as its letter `body.reference` says.
   * Said again, it changes nothing.
   */
  silenceOrder(
    orderId: string,
    body: components["schemas"]["NewSilence"],
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/orders/{order_id}/silence"> {
    return this.#client.post("/moderation/orders/{order_id}/silence", {
      path: { order_id: orderId },
      body,
      ...withSignal(signal),
    });
  }

  /**
   * `POST /moderation/orders/{order_id}/end`: says that the order no longer
   * holds, so that what was removed for it alone is shown again. Said again, it
   * changes nothing.
   */
  endOrder(
    orderId: string,
    body: components["schemas"]["NewOrderEnd"],
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/orders/{order_id}/end"> {
    return this.#client.post("/moderation/orders/{order_id}/end", {
      path: { order_id: orderId },
      body,
      ...withSignal(signal),
    });
  }

  /**
   * `POST /moderation/cases/{case_id}/crime-reports`: notes that a moderator
   * reported the case to the police. The hub sends nothing. The same note again
   * gets the first.
   */
  noteCrimeReport(
    caseId: string,
    body: components["schemas"]["CrimeReport"],
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/cases/{case_id}/crime-reports"> {
    return this.#client.post("/moderation/cases/{case_id}/crime-reports", {
      path: { case_id: caseId },
      body,
      ...withSignal(signal),
    });
  }

  /**
   * `GET /moderation/information-orders`: a page of the orders of authorities
   * for information about a person, the one entered last first. For owners.
   */
  informationOrders(
    cursor?: string,
    signal?: AbortSignal,
  ): Answer<"get", "/moderation/information-orders"> {
    return this.#client.get("/moderation/information-orders", {
      ...(cursor !== undefined && { query: { cursor } }),
      ...withSignal(signal),
    });
  }

  /**
   * `POST /moderation/information-orders`: enters one. The hub answers the same
   * order again with the first.
   */
  enterInformationOrder(
    body: components["schemas"]["NewInformationOrder"],
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/information-orders"> {
    return this.#client.post("/moderation/information-orders", { body, ...withSignal(signal) });
  }

  /**
   * `POST /moderation/information-orders/{order_id}/answer`: says that the
   * authority has the answer, or with `notAnOrder` that no authority ordered
   * this. Nothing more is given out for the order then.
   */
  answerInformationOrder(
    orderId: string,
    notAnOrder: boolean,
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/information-orders/{order_id}/answer"> {
    return this.#client.post("/moderation/information-orders/{order_id}/answer", {
      path: { order_id: orderId },
      body: { not_an_order: notAnOrder },
      ...withSignal(signal),
    });
  }

  /**
   * `POST /moderation/information-orders/{order_id}/silence`: changes until
   * when the authority forbids to tell the person.
   */
  silenceInformationOrder(
    orderId: string,
    body: components["schemas"]["NewSilence"],
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/information-orders/{order_id}/silence"> {
    return this.#client.post("/moderation/information-orders/{order_id}/silence", {
      path: { order_id: orderId },
      body,
      ...withSignal(signal),
    });
  }

  /**
   * `POST /moderation/information-orders/{order_id}/tell`: tells each person
   * whose data went out for the order. Nobody can take it back.
   */
  tellInformationOrder(
    orderId: string,
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/information-orders/{order_id}/tell"> {
    return this.#client.post("/moderation/information-orders/{order_id}/tell", {
      path: { order_id: orderId },
      ...withSignal(signal),
    });
  }

  /**
   * `GET /moderation/cases/{case_id}`: one case with its reports and its
   * decision. The hub writes each read to the staff log as `case_read`.
   */
  readCase(caseId: string, signal?: AbortSignal): Answer<"get", "/moderation/cases/{case_id}"> {
    return this.#client.get("/moderation/cases/{case_id}", {
      path: { case_id: caseId },
      ...withSignal(signal),
    });
  }

  /**
   * `GET /moderation/cases/{case_id}/post`: the post of a post's case, also
   * while a removal withholds it, verified with `viewer` as the post
   * `postId` of `author`, both hex, as the case names them; a case whose
   * author's account was deleted names none, and its post is gone.
   * `directory` reads the author's root key statement, unsigned. The staff log
   * holds one `case_read` for each opening of the case.
   */
  async casePost(options: {
    readonly caseId: string;
    readonly postId: string;
    readonly author: string | null;
    readonly viewer: ViewerState;
    readonly directory: ApiClient;
    readonly signal?: AbortSignal;
  }): Promise<CasePostRead> {
    const { caseId, author, directory: client, ...target } = options;
    const answer = await this.#client.get("/moderation/cases/{case_id}/post", {
      path: { case_id: caseId },
      ...withSignal(options.signal),
    });
    const none = recordingsOf([], () => []);
    if (!answer.ok) {
      return { state: null, read: { kind: "failed", error: answer.error }, recordings: none };
    }
    const {
      state,
      topic,
      area,
      marked_as_ad,
      paid_by,
      post,
      record,
      derivations = [],
      ...beside
    } = answer.data;
    if (state === "gone") return { state, read: { kind: "not_found" }, recordings: none };
    if (post == null || record == null || author === null) {
      return { state, read: { kind: "unverified" }, recordings: none };
    }
    const given = { ...beside, post, record };
    const read = await verifyGivenPost({ ...target, client, author, given, cameBack: "shown" });
    if (read.kind !== "verified") return { state, read, recordings: none };
    const recordings = recordingsOf(derivations, (source, derivation) => {
      const input = {
        record: fromBase64(record),
        post: fromBase64(post),
        manifest: fromBase64(beside.manifest ?? ""),
        standings: beside.directory.key_standings.map(fromBase64),
        requestedPost: fromHex(options.postId),
      };
      return options.viewer.verifyDerivation(input, source, derivation);
    });
    return {
      ...{ state, read, recordings },
      ...(topic != null && { topic }),
      ...(area != null && { area }),
      ...(marked_as_ad === true && { markedAsAd: true }),
      ...(paid_by != null && { paidBy: paid_by }),
    };
  }

  /**
   * `GET /moderation/cases/{case_id}/images/{content_id}`: an image of the
   * post or the story of a case, or a piece of the post's video or sound, also
   * one the hub serves to nobody else, as the `fetch` of `downloadImage`,
   * which checks the bytes: a refusal is an answer with the hub's status, and
   * it rejects without one. In the staff log it shares the `case_read` of the
   * case's other reads. One that a list of known pictures knows, by the case's
   * `known_images`, comes only when `known` says so, and each such read writes
   * `match_view`.
   */
  async caseImage(
    caseId: string,
    contentId: string,
    signal?: AbortSignal,
    known = false,
  ): Promise<Response> {
    const answer = await this.#client.get("/moderation/cases/{case_id}/images/{content_id}", {
      path: { case_id: caseId, content_id: contentId },
      ...(known && { query: { known } }),
      ...withSignal(signal),
    });
    return responseOf(answer);
  }

  /**
   * `GET /moderation/cases/{case_id}/previews/{content_id}`: the small WebP
   * preview the hub keeps of the photo `contentId` of a case's post or story,
   * whose bytes are on a computer its author chose, or `null` if the hub keeps
   * none. Nothing signed names these bytes, so whoever shows them says that
   * they are a preview. Rejects without an answer and on any other refusal.
   * In the staff log it shares the `case_read` of the case's other reads.
   * `known` is that of `caseImage`.
   */
  async casePreview(
    caseId: string,
    contentId: string,
    signal?: AbortSignal,
    known = false,
  ): Promise<Uint8Array | null> {
    const answer = await this.#client.get("/moderation/cases/{case_id}/previews/{content_id}", {
      path: { case_id: caseId, content_id: contentId },
      ...(known && { query: { known } }),
      ...withSignal(signal),
    });
    if (answer.ok) return new Uint8Array(await answer.data.arrayBuffer());
    if (answer.error.kind === "problem" && answer.error.status === 404) return null;
    throw answer.error;
  }

  /**
   * `GET /moderation/cases/{case_id}/comment`: the comment of a comment's
   * case, in any state, verified with `viewer` as a comment of the post's
   * list is (`verifyComments`), and only as the comment `commentId` of the
   * writer `writer` under the post `postId`, all hex, as the case names
   * them; a case whose writer's account was deleted names none, and its
   * comment is gone. `directory` reads the writer's root key statement, unsigned. The staff log
   * holds one `case_read` for each opening of the case.
   */
  async caseComment(options: {
    readonly caseId: string;
    readonly postId: string;
    readonly commentId: string;
    readonly writer: string | null;
    readonly viewer: ViewerState;
    readonly directory: ApiClient;
    readonly signal?: AbortSignal;
  }): Promise<CaseCommentRead> {
    const { signal } = options;
    const answer = await this.#client.get("/moderation/cases/{case_id}/comment", {
      path: { case_id: options.caseId },
      ...withSignal(signal),
    });
    if (!answer.ok) return { ok: false, error: answer.error };
    const { state, comment, record, published_at: publishedAt, reason } = answer.data;
    const reasonCode = reason ?? null;
    if (state === "gone" || comment == null || record == null) {
      return { ok: true, state, comment: null, reason: reasonCode };
    }
    const checked = await verifyComments({
      client: options.directory,
      viewer: options.viewer,
      postId: options.postId,
      directory: answer.data.directory,
      entries: [{ comment_id: options.commentId, comment, record, published_at: publishedAt ?? 0 }],
      cameBack: "shown",
      ...withSignal(signal),
    });
    if (!checked.ok) return checked;
    const [verified = null] = checked.comments;
    const own = verified?.comment.accountText === options.writer;
    return { ok: true, state, comment: own ? verified : null, reason: reasonCode };
  }

  /**
   * `GET /moderation/cases/{case_id}/story`: the story of a story's case,
   * in any state, verified with `viewer` as the story `storyId` of
   * `author`, both hex, as the case names them; a case whose author's
   * account was deleted names none, and its story is gone. `directory`
   * reads the author's root key statement, unsigned. The staff log
   * holds one `case_read` for each opening of the case.
   */
  async caseStory(options: {
    readonly caseId: string;
    readonly storyId: string;
    readonly author: string | null;
    readonly viewer: ViewerState;
    readonly directory: ApiClient;
    readonly signal?: AbortSignal;
  }): Promise<CaseStoryRead> {
    const { author, viewer, signal } = options;
    const answer = await this.#client.get("/moderation/cases/{case_id}/story", {
      path: { case_id: options.caseId },
      ...withSignal(signal),
    });
    if (!answer.ok) return { ok: false, error: answer.error };
    const { state, story, record, manifest, mention, directory, delisted } = answer.data;
    const { derivations = [], marked_as_ad: markedAsAd = false, paid_by: paidBy } = answer.data;
    const recordings = recordingsOf([], () => []);
    const unshown = { ok: true, state, story: null, markedAsAd, delisted, recordings } as const;
    if (story == null || record == null || author === null) return unshown;
    addCertificates(viewer, directory.hub_key_certificates);
    const error = await pinAccounts(options.directory, viewer, [author], signal);
    if (error?.kind === "network") return { ok: false, error };
    return checkWithPins(options.directory, viewer, signal, (failed): CaseStoryRead => {
      try {
        const input = {
          record: fromBase64(record),
          story: fromBase64(story),
          standings: directory.key_standings.map(fromBase64),
          requestedStory: fromHex(options.storyId),
          requestedAccount: fromHex(author),
        };
        const signed = manifest == null ? undefined : fromBase64(manifest);
        const parts = {
          ...input,
          ...(signed !== undefined && { manifest: signed }),
          ...(mention != null && { mention: fromBase64(mention) }),
        };
        const verified = viewer.verifyStoryForCase(parts, "shown");
        const shown = { ...unshown, story: verified, ...(paidBy != null && { paidBy }) };
        if (signed === undefined) return shown;
        const playable = recordingsOf(derivations, (_, derivation) =>
          viewer.verifyStoryDerivation({ ...input, manifest: signed }, derivation, true),
        );
        return { ...shown, recordings: playable };
      } catch (failure: unknown) {
        failed(author, failure);
        return unshown;
      }
    });
  }

  /**
   * `GET /moderation/cases/{case_id}/profile`: the words a profile's case
   * is about, beside what the profile says now. A profile is not signed, so
   * there is nothing to verify: both are the hub's word. The staff log
   * holds one `case_read` for each opening of the case.
   */
  caseProfile(
    caseId: string,
    signal?: AbortSignal,
  ): Answer<"get", "/moderation/cases/{case_id}/profile"> {
    return this.#client.get("/moderation/cases/{case_id}/profile", {
      path: { case_id: caseId },
      ...withSignal(signal),
    });
  }

  /**
   * `GET /moderation/cases/{case_id}/organisation`: the words an
   * organisation's case is about, beside what its page says now. Nothing
   * signs them, as with a profile. The staff log
   * holds one `case_read` for each opening of the case.
   */
  caseOrganisation(
    caseId: string,
    signal?: AbortSignal,
  ): Answer<"get", "/moderation/cases/{case_id}/organisation"> {
    return this.#client.get("/moderation/cases/{case_id}/organisation", {
      path: { case_id: caseId },
      ...withSignal(signal),
    });
  }

  /** `GET /moderation/cases/{case_id}/project`: the same for a project's case. */
  caseProject(
    caseId: string,
    signal?: AbortSignal,
  ): Answer<"get", "/moderation/cases/{case_id}/project"> {
    return this.#client.get("/moderation/cases/{case_id}/project", {
      path: { case_id: caseId },
      ...withSignal(signal),
    });
  }

  /**
   * `GET /moderation/cases/{case_id}/request`: the words that one side of a
   * request to work together had written when its case opened. Nothing signs
   * them, as with a profile.
   */
  caseRequest(
    caseId: string,
    signal?: AbortSignal,
  ): Answer<"get", "/moderation/cases/{case_id}/request"> {
    return this.#client.get("/moderation/cases/{case_id}/request", {
      path: { case_id: caseId },
      ...withSignal(signal),
    });
  }

  /**
   * `GET /moderation/cases/{case_id}/messages`: the messages a case of
   * messages is about. The hub proved that the account sent them, and vouches for it: a
   * client cannot check its tags. The staff log
   * holds one `case_read` for each opening of the case.
   */
  caseMessages(
    caseId: string,
    signal?: AbortSignal,
  ): Answer<"get", "/moderation/cases/{case_id}/messages"> {
    return this.#client.get("/moderation/cases/{case_id}/messages", {
      path: { case_id: caseId },
      ...withSignal(signal),
    });
  }

  /**
   * `GET /moderation/cases/{case_id}/messages/{message_id}/photo`: the photo
   * of a message a case is about, which the hub opens for this answer. Nothing
   * says that the bytes are an image: check that before a decoder gets them.
   * It answers and rejects, and the staff log holds it, as `caseImage`.
   */
  async caseMessagePhoto(caseId: string, message: string, signal?: AbortSignal): Promise<Response> {
    const answer = await this.#client.get(
      "/moderation/cases/{case_id}/messages/{message_id}/photo",
      { path: { case_id: caseId, message_id: message }, ...withSignal(signal) },
    );
    return responseOf(answer);
  }

  /**
   * `POST /moderation/cases/{case_id}/decision`: decides an open case and
   * closes it. The same moderator sending the same decision again gets the
   * first one back; any other decision of a closed case gets `case_closed`.
   */
  decide(
    caseId: string,
    decision: components["schemas"]["NewDecision"],
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/cases/{case_id}/decision"> {
    return this.#client.post("/moderation/cases/{case_id}/decision", {
      path: { case_id: caseId },
      body: decision,
      ...withSignal(signal),
    });
  }

  /**
   * `POST /moderation/cases/{case_id}/notice`: lets the author read the removal
   * of a known picture before its time. For an owner. A repeat changes nothing.
   */
  tellAuthor(
    caseId: string,
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/cases/{case_id}/notice"> {
    return this.#client.post("/moderation/cases/{case_id}/notice", {
      path: { case_id: caseId },
      ...withSignal(signal),
    });
  }

  /** `POST /moderation/cases/{case_id}/suspension-end`. The same reasons again get the same answer. */
  endSuspension(
    caseId: string,
    end: components["schemas"]["NewSuspensionEnd"],
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/cases/{case_id}/suspension-end"> {
    return this.#client.post("/moderation/cases/{case_id}/suspension-end", {
      path: { case_id: caseId },
      body: end,
      ...withSignal(signal),
    });
  }

  /** `POST /moderation/cases/{case_id}/take-back`. The same reasons again get the same answer. */
  takeBack(
    caseId: string,
    taken: components["schemas"]["NewTakeBack"],
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/cases/{case_id}/take-back"> {
    return this.#client.post("/moderation/cases/{case_id}/take-back", {
      path: { case_id: caseId },
      body: taken,
      ...withSignal(signal),
    });
  }

  /**
   * `GET /moderation/complaints`: a page of the open complaints, oldest
   * first, after the page whose `next_cursor` is `cursor`, if given. It
   * holds no text, and the hub logs nothing.
   */
  complaints(cursor?: string, signal?: AbortSignal): Answer<"get", "/moderation/complaints"> {
    return this.#client.get("/moderation/complaints", {
      ...(cursor !== undefined && { query: { cursor } }),
      ...withSignal(signal),
    });
  }

  /**
   * `POST /moderation/complaints/{complaint_id}/decision`: decides a
   * complaint once. The same moderator sending the same decision again gets
   * the first one back; any other decision of it gets `complaint_decided`.
   */
  decideComplaint(
    complaintId: string,
    decision: components["schemas"]["NewComplaintDecision"],
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/complaints/{complaint_id}/decision"> {
    return this.#client.post("/moderation/complaints/{complaint_id}/decision", {
      path: { complaint_id: complaintId },
      body: decision,
      ...withSignal(signal),
    });
  }

  /**
   * `POST /costs/entries`: takes in cost entries under the ledger's rules.
   * Requires `enter_costs`. An entry already there with the same values
   * counts as already in the ledger.
   */
  enterCosts(
    entries: components["schemas"]["NewEntry"][],
    signal?: AbortSignal,
  ): Answer<"post", "/costs/entries"> {
    return this.#client.post("/costs/entries", {
      body: { entries },
      ...withSignal(signal),
    });
  }

  /** `GET /posts/staff/collections`: the collections in Explore, also ended ones. Requires `curate`, as the next three. */
  collections(signal?: AbortSignal): Answer<"get", "/posts/staff/collections"> {
    return this.#client.get("/posts/staff/collections", withSignal(signal));
  }

  /** `PUT /posts/staff/collections/{id}`: opens a collection or changes it. The same body again changes nothing. */
  putCollection(
    id: string,
    body: components["schemas"]["NewCollection"],
    signal?: AbortSignal,
  ): Answer<"put", "/posts/staff/collections/{id}"> {
    return this.#client.put("/posts/staff/collections/{id}", {
      path: { id },
      body,
      ...withSignal(signal),
    });
  }

  /** `DELETE /posts/staff/collections/{id}`: ends a collection now. */
  endCollection(
    id: string,
    signal?: AbortSignal,
  ): Answer<"delete", "/posts/staff/collections/{id}"> {
    return this.#client.delete("/posts/staff/collections/{id}", {
      path: { id },
      ...withSignal(signal),
    });
  }

  /**
   * `GET /posts/staff/candidates/{post_id}`: a post a curator may choose,
   * verified with `viewer` as the post `postId`, hex, of the account it names
   * itself. `directory` reads the author's root key statement, unsigned.
   */
  async candidate(options: {
    readonly postId: string;
    readonly viewer: ViewerState;
    readonly directory: ApiClient;
    readonly signal?: AbortSignal;
  }): Promise<CandidateRead> {
    const { directory: client, ...target } = options;
    const answer = await this.#client.get("/posts/staff/candidates/{post_id}", {
      path: { post_id: options.postId },
      ...withSignal(options.signal),
    });
    if (!answer.ok) {
      const { error } = answer;
      const gone = error.kind === "problem" && error.is("post_not_found");
      return { read: gone ? { kind: "not_found" } : { kind: "failed", error } };
    }
    const { publication: record, unfit, topic, ...beside } = answer.data;
    const given = { ...beside, record };
    const read = await verifyGivenPost({
      ...target,
      client,
      author: null,
      given,
      cameBack: "shown",
    });
    if (read.kind !== "verified") return { read };
    return { read, ...(unfit != null && { unfit }), ...(topic != null && { topic }) };
  }

  /** `GET /payments/cases`: the payments staff must look at. Requires `enter_costs`, as the next two. */
  paymentCases(signal?: AbortSignal): Answer<"get", "/payments/cases"> {
    return this.#client.get("/payments/cases", withSignal(signal));
  }

  /** `GET /payments/cases/{id}`: any payment, also one that is no case. */
  paymentCase(id: string, signal?: AbortSignal): Answer<"get", "/payments/cases/{id}"> {
    return this.#client.get("/payments/cases/{id}", { path: { id }, ...withSignal(signal) });
  }

  /**
   * `POST /payments/cases/{id}/actions`: acts on a payment. The same member
   * sending the same action again, with its id, does nothing more and gets
   * the payment.
   */
  actOnPayment(
    id: string,
    action: components["schemas"]["PaymentActionInput"],
    signal?: AbortSignal,
  ): Answer<"post", "/payments/cases/{id}/actions"> {
    return this.#client.post("/payments/cases/{id}/actions", {
      path: { id },
      body: action,
      ...withSignal(signal),
    });
  }

  /**
   * `GET /payments/books/{month}`: the accounts of `month`, `YYYY-MM`, and its
   * commission by country. Each read writes `books_read` to the staff log.
   */
  monthBooks(month: string, signal?: AbortSignal): Answer<"get", "/payments/books/{month}"> {
    return this.#client.get("/payments/books/{month}", { path: { month }, ...withSignal(signal) });
  }

  /** `GET /collaborations/objections`: the objections that wait for staff. Requires `enter_costs`, as the next two. */
  objections(signal?: AbortSignal): Answer<"get", "/collaborations/objections"> {
    return this.#client.get("/collaborations/objections", withSignal(signal));
  }

  /**
   * `GET /collaborations/objections/{id}`: an objection with what both sides
   * agreed, showed and said. Each read writes `objection_read` to the staff log.
   */
  objection(id: string, signal?: AbortSignal): Answer<"get", "/collaborations/objections/{id}"> {
    return this.#client.get("/collaborations/objections/{id}", {
      path: { id },
      ...withSignal(signal),
    });
  }

  /**
   * `POST /collaborations/objections/{id}/decision`: sends the money of the part
   * out or back, for good. The same member sending the same decision again
   * changes nothing.
   */
  decideObjection(
    id: string,
    decision: components["schemas"]["CollaborationDecisionInput"],
    signal?: AbortSignal,
  ): Answer<"post", "/collaborations/objections/{id}/decision"> {
    return this.#client.post("/collaborations/objections/{id}/decision", {
      path: { id },
      body: decision,
      ...withSignal(signal),
    });
  }

  /**
   * `GET /costs/entries`: a page of the ledger's entries of `month`,
   * `YYYY-MM`, after the page whose `next_after` is `after`, if given.
   * Requires `enter_costs`.
   */
  costEntries(
    month: string,
    after?: string,
    signal?: AbortSignal,
  ): Answer<"get", "/costs/entries"> {
    return this.#client.get("/costs/entries", {
      query: { month, ...(after !== undefined && { after }) },
      ...withSignal(signal),
    });
  }

  /**
   * `GET /staff/log`: up to 100 entries, newest first, before the seq
   * `before` if given, and the head hash.
   */
  log(before?: number, signal?: AbortSignal): Answer<"get", "/staff/log"> {
    return this.#client.get("/staff/log", {
      ...(before !== undefined && { query: { before } }),
      ...withSignal(signal),
    });
  }

  /** `GET /moderation/transparency/{year}`: the numbers of a counted year. Requires `read_staff_log`. */
  transparency(
    year: string,
    signal?: AbortSignal,
  ): Answer<"get", "/moderation/transparency/{year}"> {
    return this.#client.get("/moderation/transparency/{year}", {
      path: { year },
      ...withSignal(signal),
    });
  }

  /** `POST /moderation/transparency/{year}`: publishes it for good; again, answers the first. Requires `manage_staff`. */
  publishTransparency(
    year: string,
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/transparency/{year}"> {
    return this.#client.post("/moderation/transparency/{year}", {
      path: { year },
      ...withSignal(signal),
    });
  }
}

/**
 * The routes of the operations service (`bins/ws-ops`, `api/ops.openapi.json`),
 * each signed by `signer` as a staff request for the hub's audience, which
 * is what the service verifies. Made from the service's base URL.
 */
export class StaffOpsClient {
  readonly #client: OpsClient;

  constructor(config: StaffClientConfig) {
    this.#client = createOpsClient(clientConfig(config));
  }

  /**
   * `GET /ops/servers`: the project's servers, for a member with
   * `operate_infrastructure`, as the provider answered at most 60 seconds ago.
   */
  servers(signal?: AbortSignal): Promise<ApiResult<Operation<"/ops/servers", "get", opsPaths>>> {
    return this.#client.get("/ops/servers", withSignal(signal));
  }

  /**
   * `GET /ops/volumes`: the project's volumes, for a member with
   * `operate_infrastructure`, as the provider answered at most 60 seconds ago.
   */
  volumes(signal?: AbortSignal): Promise<ApiResult<Operation<"/ops/volumes", "get", opsPaths>>> {
    return this.#client.get("/ops/volumes", withSignal(signal));
  }

  /**
   * `GET /ops/programs`: which of the hub's programs runs on which server in
   * which version, for a member with `operate_infrastructure`.
   */
  programs(signal?: AbortSignal): Promise<ApiResult<Operation<"/ops/programs", "get", opsPaths>>> {
    return this.#client.get("/ops/programs", withSignal(signal));
  }

  /**
   * `GET /ops/servers/{id}/load`: how many cores of the server `id` were
   * busy and how much it sent in its last 24 full hours. The service keeps
   * each server's last read for 60 seconds.
   */
  load(
    id: number,
    signal?: AbortSignal,
  ): Promise<ApiResult<Operation<"/ops/servers/{id}/load", "get", opsPaths>>> {
    return this.#client.get("/ops/servers/{id}/load", {
      path: { id: String(id) },
      ...withSignal(signal),
    });
  }

  /**
   * `POST /ops/servers/{id}/reboot`: asks the provider to reboot the server
   * `id` of the list gracefully. Within five minutes of an accepted reboot
   * the service answers every request for that server with the same action.
   */
  reboot(
    id: number,
    signal?: AbortSignal,
  ): Promise<ApiResult<Operation<"/ops/servers/{id}/reboot", "post", opsPaths>>> {
    return this.#client.post("/ops/servers/{id}/reboot", {
      path: { id: String(id) },
      ...withSignal(signal),
    });
  }

  /**
   * `GET /ops/servers/{id}/reboot/{action_id}`: how the reboot `actionId`,
   * as `reboot` answered it, of the server `id` stands. The service keeps
   * each server's last read for 60 seconds and answers it again in that time.
   */
  readReboot(
    id: number,
    actionId: number,
    signal?: AbortSignal,
  ): Promise<ApiResult<Operation<"/ops/servers/{id}/reboot/{action_id}", "get", opsPaths>>> {
    return this.#client.get("/ops/servers/{id}/reboot/{action_id}", {
      path: { id: String(id), action_id: String(actionId) },
      ...withSignal(signal),
    });
  }
}
