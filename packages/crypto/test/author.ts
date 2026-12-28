// An account in the test's own process that publishes posts with images
// to a hub through the client's own code, `preparePost` and `publishPost`,
// as the composer will. The app's tests against a real hub use it to give
// a reader posts with images to show.

import { type ApiClient, createApiClient, type FetchFunction } from "@whitespace/api-client";
import * as glue from "../src/generated/ws_ffi.js";
import {
  type AspectRatioCode,
  createAccount,
  type MediaStoryResumable,
  MemoryPendingStore,
  MemorySecretStore,
  type PendingPost,
  type PublishResult,
  preparePost,
  publishPost,
  publishVideoStory,
  type Session,
  systemClock,
  type WhitespaceCrypto,
} from "../src/index.ts";

/** A video of a post: an MP4 file, a JPEG of exactly its size, and its description. */
export interface Film {
  readonly file: Uint8Array;
  readonly poster: Uint8Array;
  readonly altText: string;
}

/** What `clean` writes of `file`, in memory, and what it says of it. */
function cleaned<Made>(file: Uint8Array, clean: (host: glue.CopyHost) => Made) {
  const pieces: Uint8Array[] = [];
  const made = clean({
    sourceLength: file.length,
    readSource: (offset, length) => file.slice(offset, offset + length),
    writeCopy: (piece) => void pieces.push(piece.slice()),
  });
  return { made, bytes: new Uint8Array(Buffer.concat(pieces)) };
}

/** The clean copy of a file of sound, by the client core that loaded, and its block. */
export function soundOf(crypto: WhitespaceCrypto, file: Uint8Array) {
  const { made, bytes } = cleaned(file, glue.cleanSound);
  const { size, durationMillis } = made;
  const sound = { contentId: crypto.contentId(bytes), size, durationMillis, title: "A sound" };
  return { bytes, block: { kind: "sound" as const, sound } };
}

/** The clean copy of `film` in memory, by the client core that loaded, and its block. */
function videoOf(crypto: WhitespaceCrypto, { file, poster, altText }: Film) {
  const { made, bytes } = cleaned(file, (host) => glue.cleanVideo(host, 600));
  const { width, height } = made;
  const { size, durationMillis } = made.file;
  const [contentId, picture] = [crypto.contentId(bytes), crypto.contentId(poster)];
  const video = {
    ...{ contentId, size, width, height, durationMillis, altText },
    ...{ poster: picture, posterSize: poster.length },
  };
  return { bytes, block: { kind: "video" as const, video } };
}

/** Publishes `film` as a story of `session`, once the hub has checked it, and answers its id. */
export async function filmStory(
  crypto: WhitespaceCrypto,
  { session, client }: Pick<Author, "session" | "client">,
  film: Film,
): Promise<string> {
  const { bytes, block } = videoOf(crypto, film);
  const files = new Map([bytes, film.poster].map((file) => [crypto.contentIdText(file), file]));
  const send = (resumable?: MediaStoryResumable) =>
    publishVideoStory({
      ...{ crypto, session, client, fetch: globalThis.fetch, clock: systemClock },
      video: block.video,
      bytes: async (id) => files.get(id) ?? new Uint8Array(),
      ...(resumable !== undefined && { resumable }),
    });
  let sent = await send();
  // The time limit of the test ends this for a hub that never checks the video.
  while (sent.kind === "retry" && sent.reason === "scan_pending") {
    await new Promise((resolve) => setTimeout(resolve, 200));
    sent = await send(sent.resumable);
  }
  if (sent.kind !== "published") throw new Error(`the story is not published: ${sent.kind}`);
  return sent.storyId;
}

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
  /** Publishes a post of `text`, then `pictures`, `film` and `sound`, in that order, once the hub has checked them. */
  publish(
    text: string,
    pictures: readonly Picture[],
    film?: Film,
    sound?: ReturnType<typeof soundOf>,
  ): Promise<PublishResult>;
}

const plainFetch: FetchFunction = (input, init) => globalThis.fetch(input, init);

/** For `createAccount`: accepts the terms of a hub that has some, as the app does. */
export async function acceptedTerms(baseUrl: string, fetch = plainFetch) {
  const shown = await createApiClient({ baseUrl, fetch }).get("/legal/{document}/{language}", {
    path: { document: "terms", language: "en" },
  });
  return shown.ok ? { terms: { text: shown.data, minimumAge: 16 } } : {};
}

/**
 * Creates an account at the hub at `url` with the profile `handle` and
 * `name`. `fetch` carries every request, the provider's included.
 */
export async function imageAuthor(
  crypto: WhitespaceCrypto,
  hub: { readonly url: string; readonly rootKey: Uint8Array },
  profile: { readonly handle: string; readonly name: string },
  fetch = plainFetch,
): Promise<Author> {
  const created = await createAccount(crypto, {
    ...(await acceptedTerms(hub.url, fetch)),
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
  fetch = plainFetch,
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
    publish: async (text, pictures, film, sound) => {
      const video = film && videoOf(crypto, film);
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
          ...(video === undefined ? [] : [video.block]),
          ...(sound === undefined ? [] : [sound.block]),
        ],
        language: "en",
      });
      if (!prepared.ok) throw new Error(`the draft is refused: ${prepared.fault.code}`);
      const files = pictures.map(({ bytes }) => bytes);
      if (film !== undefined && video !== undefined) files.push(film.poster, video.bytes);
      if (sound !== undefined) files.push(sound.bytes);
      const byId = new Map(files.map((bytes) => [crypto.contentIdText(bytes), bytes]));
      const store = new MemoryPendingStore();
      const send = (pending: PendingPost) =>
        publishPost({
          crypto,
          session,
          client,
          fetch,
          clock: systemClock,
          pending,
          bytes: async (id) => byId.get(id) ?? new Uint8Array(),
          save: (next) => store.save(next),
        });
      let sent = await send(store.put(prepared.pending));
      // The time limit of the test ends this for a hub that never checks the video.
      while (sent.kind === "retry" && sent.reason === "scan_pending") {
        await new Promise((resolve) => setTimeout(resolve, 200));
        sent = await send(sent.pending);
      }
      return sent;
    },
  };
}
