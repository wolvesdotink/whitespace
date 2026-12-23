// An account in the test's own process that publishes posts with images
// to a hub through the client's own code, `preparePost` and `publishPost`,
// as the composer will. The app's tests against a real hub use it to give
// a reader posts with images to show.

import { type ApiClient, createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  type AspectRatioCode,
  createAccount,
  MemoryPendingStore,
  MemorySecretStore,
  type PublishResult,
  preparePost,
  publishPost,
  type Session,
  systemClock,
  type WhitespaceCrypto,
} from "../src/index.ts";

/** One image of a post: PNG bytes, their pixel size and the alt text. */
export interface Picture {
  readonly bytes: Uint8Array;
  readonly width: number;
  readonly height: number;
  readonly altText?: string;
}

/** The ratio code of `width` by `height`, or an error if the protocol has none. */
export function ratioCode(width: number, height: number): AspectRatioCode {
  const codes: readonly [AspectRatioCode, number, number][] = [
    [1, 1, 1],
    [2, 4, 5],
    [3, 3, 4],
    [4, 9, 16],
    [5, 4, 3],
    [6, 16, 9],
  ];
  const found = codes.find(([, w, h]) => width * h === height * w);
  if (found === undefined) throw new Error(`no ratio code for ${width} by ${height}`);
  return found[0];
}

export interface Author {
  /** The account id, 32 lowercase hex digits. */
  readonly account: string;
  readonly session: Session;
  readonly client: ApiClient;
  /** Publishes a post of `text` and then `pictures`, in that order. */
  publish(text: string, pictures: readonly Picture[]): Promise<PublishResult>;
}

/**
 * Creates an account at the hub at `url` with the profile `handle` and
 * `name`. `fetch` carries every request, the provider's included.
 */
export async function imageAuthor(
  crypto: WhitespaceCrypto,
  hub: { readonly url: string; readonly rootKey: Uint8Array },
  profile: { readonly handle: string; readonly name: string },
  fetch: FetchFunction = (input, init) => globalThis.fetch(input, init),
): Promise<Author> {
  // Accepts the terms of a hub that has some, as the app does.
  const shown = await createApiClient({ baseUrl: hub.url, fetch }).get(
    "/legal/{document}/{language}",
    { path: { document: "terms", language: "en" } },
  );
  const created = await createAccount(crypto, {
    ...(shown.ok && { terms: { text: shown.data, minimumAge: 16 } }),
    baseUrl: hub.url,
    hubRootKey: hub.rootKey,
    store: new MemorySecretStore(),
    allowCleartextSigning: true,
    fetch,
  });
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
  const author = authorOf(crypto, hub.url, created.session, fetch);
  const saved = await author.client.put("/profiles/me", {
    body: { handle: profile.handle, display_name: profile.name, bio: null },
  });
  if (!saved.ok) throw new Error("the hub refused the profile");
  return author;
}

/**
 * The account of `session` as an author at the hub at `url`, such as an
 * account a browser created, whose stored record the test read.
 */
export function authorOf(
  crypto: WhitespaceCrypto,
  url: string,
  session: Session,
  fetch: FetchFunction = (input, init) => globalThis.fetch(input, init),
): Author {
  const client = createApiClient({
    baseUrl: url,
    allowCleartextSigning: true,
    signer: session.signer(),
    fetch,
  });
  return {
    account: session.accountText,
    session,
    client,
    publish: async (text, pictures) => {
      const prepared = preparePost(crypto, {
        blocks: [
          { kind: "text", text },
          ...pictures.map((picture) => ({
            kind: "image" as const,
            image: {
              contentId: crypto.contentId(picture.bytes),
              size: picture.bytes.length,
              mediaType: "image/png",
              width: picture.width,
              height: picture.height,
              aspectRatio: ratioCode(picture.width, picture.height),
              ...(picture.altText !== undefined && { altText: picture.altText }),
            },
          })),
        ],
        language: "en",
      });
      if (!prepared.ok) throw new Error(`the draft is refused: ${prepared.fault.code}`);
      const byId = new Map(pictures.map((p) => [crypto.contentIdText(p.bytes), p.bytes]));
      const store = new MemoryPendingStore();
      return publishPost({
        crypto,
        session,
        client,
        fetch,
        clock: systemClock,
        pending: store.put(prepared.pending),
        bytes: async (id) => byId.get(id) ?? new Uint8Array(),
        save: (next) => store.save(next),
      });
    },
  };
}
