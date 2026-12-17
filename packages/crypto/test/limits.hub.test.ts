// What the real hub and its provider answer at their limits, and the typed
// result the client gives for each: the answers of the storage HTTP binding
// a real provider is needed for, the image refusals of the scan, each with
// an image built for it, and the edges of a draft. Whatever `checkPostDraft`
// passes is published, and whatever the hub refuses for a reason the app
// can know before an upload, the draft check refuses first.

import { readFileSync } from "node:fs";
import { request as httpRequest } from "node:http";
import { join } from "node:path";
import { type ApiClient, createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  createAccount,
  loadCrypto,
  MemorySecretStore,
  type PendingPost,
  type PostDraft,
  type PublishResult,
  preparePost,
  publishPost,
  type Session,
  systemClock,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { Drafts } from "./drafts.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";
import { exifLocation, exifOrientation, jpegOriented, png, pngClaiming, text } from "./png.ts";

/** The byte limit of an account at this hub: a few small images fit, a large one does not. */
const ACCOUNT_BYTES = 200_000;

let hub: TestHub | undefined;
let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
  hub = await startHub({
    env: { WS_STORAGE_MAX_ACCOUNT_BYTES: String(ACCOUNT_BYTES), WS_STORAGE_MAX_UPLOADS: "1" },
  });
});

afterAll(async () => {
  await stopAllHubs();
});

function running(): TestHub {
  if (hub === undefined) throw new Error("the hub did not start");
  return hub;
}

interface Account {
  session: Session;
  client: ApiClient;
}

async function newAccount(): Promise<Account> {
  const created = await createAccount(crypto, {
    baseUrl: running().url,
    hubRootKey: running().rootKey,
    store: new MemorySecretStore(),
    allowCleartextSigning: true,
  });
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
  return { session: created.session, client: created.client };
}

interface Picture {
  readonly bytes: Uint8Array;
  readonly mediaType?: string;
  readonly width: number;
  readonly height: number;
  readonly aspectRatio?: 1 | 2 | 3 | 4 | 5 | 6;
  readonly altText?: string;
}

function draftOf(pictures: readonly Picture[], texts: readonly string[] = ["Edges."]): PostDraft {
  return {
    blocks: [
      ...texts.map((t) => ({ kind: "text" as const, text: t })),
      ...pictures.map((p) => ({
        kind: "image" as const,
        image: {
          contentId: crypto.contentId(p.bytes),
          size: p.bytes.length,
          mediaType: p.mediaType ?? "image/png",
          width: p.width,
          height: p.height,
          aspectRatio: p.aspectRatio ?? 1,
          altText: p.altText ?? "A test image.",
        },
      })),
    ],
    language: "en",
  };
}

/** Publishes `draft` with `account`, the bytes from `pictures`, through `fetch`. */
function publisher(
  account: Account,
  pictures: readonly Picture[],
  fetch: FetchFunction = globalThis.fetch,
) {
  const byId = new Map(pictures.map((p) => [crypto.contentIdText(p.bytes), p.bytes]));
  const drafts = new Drafts();
  const client = createApiClient({
    baseUrl: running().url,
    allowCleartextSigning: true,
    signer: account.session.signer(),
    fetch,
  });
  const run = (pending: PendingPost): Promise<PublishResult> =>
    publishPost({
      crypto,
      session: account.session,
      client,
      fetch,
      clock: systemClock,
      pending: drafts.put(pending),
      bytes: async (id) => byId.get(id) ?? new Uint8Array(),
      save: drafts.save,
    });
  return { run, drafts };
}

function prepared(draft: PostDraft): PendingPost {
  const result = preparePost(crypto, draft);
  if (!result.ok) throw new Error(`the draft is refused: ${JSON.stringify(result.fault)}`);
  return result.pending;
}

async function publishes(pictures: readonly Picture[], texts?: readonly string[]) {
  const { run } = publisher(await newAccount(), pictures);
  const result = await run(prepared(draftOf(pictures, texts)));
  expect(result.kind === "published" ? "published" : JSON.stringify(result)).toBe("published");
}

const jpeg = () =>
  new Uint8Array(
    readFileSync(join(__dirname, "../../../crates/ws-imaging/tests/fixtures/baseline.jpg")),
  );

describe("the scan's refusals reach the app with the image at fault", () => {
  const good = () => png(16, 16, 70);
  test.each([
    ["image_location_metadata", () => png(16, 16, 71, [exifLocation()])],
    ["image_personal_metadata", () => png(16, 16, 72, [text("Author", "Someone")])],
    ["image_unsupported_orientation", () => png(16, 16, 73, [exifOrientation(6)])],
    ["image_truncated", () => good().slice(0, good().length - 20)],
    ["image_trailing_data", () => Uint8Array.from([...good(), 0, 0, 0, 0])],
    ["image_type_mismatch", () => jpeg()],
    [
      "image_malformed",
      () => {
        // A bit depth PNG does not have.
        const bytes = good();
        bytes[24] = 7;
        return bytes;
      },
    ],
  ])("%s", async (code, image) => {
    const bytes = image();
    const pictures = [{ bytes, width: 16, height: 16 }];
    const { run } = publisher(await newAccount(), pictures);
    expect(await run(prepared(draftOf(pictures)))).toMatchObject({
      kind: "refused",
      refusal: { code, objects: [crypto.contentIdText(bytes)] },
    });
  });

  test("image_over_limit: the draft check refuses more than 2^26 pixels before an upload", async () => {
    const at = (side: number) =>
      preparePost(crypto, draftOf([{ bytes: png(16, 16, 94), width: side, height: side }]));
    expect(at(8192).ok).toBe(true);
    expect(at(8193)).toEqual({ ok: false, fault: { code: "over_limit", block: 1 } });
  });

  test("image_over_limit: a file larger than the size the app gave is refused by the hub", async () => {
    // The header claims 16385 by 16385; the app declares 16 by 16, which
    // the draft check cannot doubt.
    const bytes = pngClaiming(16385, 16385);
    const pictures = [{ bytes, width: 16, height: 16 }];
    const { run } = publisher(await newAccount(), pictures);
    expect(await run(prepared(draftOf(pictures)))).toMatchObject({
      kind: "refused",
      refusal: { code: "image_over_limit", objects: [crypto.contentIdText(bytes)] },
    });
  });
});

describe("the provider's answers that need a real provider", () => {
  test("an upload cut mid-body is sent again, and the object is stored once", async () => {
    const image = png(16, 16, 80);
    const pictures = [{ bytes: image, width: 16, height: 16 }];
    let cut = true;
    // The first upload goes out with its full Content-Length and half its
    // body, then the connection closes.
    const fetch: FetchFunction = async (input, init) => {
      const url = new URL(String(input));
      if (cut && init.method === "POST" && url.pathname.endsWith("/v1/uploads")) {
        cut = false;
        await halfUpload(url, new Headers(init.headers), init.body as Uint8Array);
        throw new TypeError("the connection broke");
      }
      return globalThis.fetch(input, init);
    };
    const { run, drafts } = publisher(await newAccount(), pictures, fetch);
    let result = await run(prepared(draftOf(pictures)));
    // The HEAD finds nothing; the next runs send the bytes again under the
    // same grant, waiting while the provider still holds the cut upload.
    for (let round = 0; round < 5 && result.kind === "retry"; round++) {
      expect(["network", "upload_running"]).toContain(result.reason);
      result = await run(drafts.current());
    }
    expect(result.kind).toBe("published");
    const head = await globalThis.fetch(
      `${running().url}/hosted-storage/v1/objects/${crypto.contentIdText(image)}`,
      { method: "HEAD" },
    );
    expect(head.status).toBe(200);
  });

  test("an object the provider already holds is published again without trouble", async () => {
    const image = png(16, 16, 81);
    const pictures = [{ bytes: image, width: 16, height: 16 }];
    await publishes(pictures);
    await publishes(pictures, ["The same picture, from another account."]);
  });

  test("a grant used twice: grant_in_use, then HEAD says the provider holds it", async () => {
    const image = png(16, 16, 82);
    const pictures = [{ bytes: image, width: 16, height: 16 }];
    const account = await newAccount();
    const { run, drafts } = publisher(account, pictures);
    expect((await run(prepared(draftOf(pictures)))).kind).toBe("published");
    // The value as it was right after the grant, before its upload: a run
    // from it uploads under the same grant again.
    const granted = drafts.saved.find((value) => {
      const state = value.uploads[crypto.contentIdText(image)];
      return state?.step === "granted" && !state.sent;
    });
    if (granted === undefined) throw new Error("no granted value was saved");
    const log: string[] = [];
    const logging: FetchFunction = (input, init) => {
      log.push(`${init.method ?? "GET"} ${new URL(String(input)).pathname}`);
      return globalThis.fetch(input, init);
    };
    const again = publisher(account, pictures, logging);
    expect((await again.run({ ...granted, revision: 0 })).kind).toBe("published");
    expect(log.filter((l) => l.includes("/hosted-storage/"))).toEqual([
      "POST /hosted-storage/v1/uploads",
      `HEAD /hosted-storage/v1/objects/${crypto.contentIdText(image)}`,
    ]);
  });

  test("the account's limit of unexpired grants: 429, retry with a wait", async () => {
    const account = await newAccount();
    for (let i = 0; i < 64; i++) {
      const bytes = png(4, 4, 1000 + i);
      const granted = await account.client.post("/media/grants", {
        body: {
          content_id: crypto.contentIdText(bytes),
          size: bytes.length,
          media_type: 2,
          role: 1,
        },
      });
      expect(granted.ok).toBe(true);
    }
    const image = png(16, 16, 83);
    const pictures = [{ bytes: image, width: 16, height: 16 }];
    expect(await publisher(account, pictures).run(prepared(draftOf(pictures)))).toMatchObject({
      kind: "retry",
      reason: "rate_limited",
    });
  });

  test("the account's limit of uploads at once: 429, retry with a wait", async () => {
    const account = await newAccount();
    const held = png(16, 16, 84);
    const granted = await account.client.post("/media/grants", {
      body: { content_id: crypto.contentIdText(held), size: held.length, media_type: 2, role: 1 },
    });
    if (!granted.ok) throw new Error("no grant");
    // One upload that sends its headers and stays open: the hub allows one.
    const open = await openUpload(
      new URL(`${granted.data.base_url}/v1/uploads`),
      granted.data.grant,
      held,
    );
    try {
      const image = png(16, 16, 85);
      const pictures = [{ bytes: image, width: 16, height: 16 }];
      expect(await publisher(account, pictures).run(prepared(draftOf(pictures)))).toMatchObject({
        kind: "retry",
        reason: "rate_limited",
      });
    } finally {
      open.destroy();
    }
  });

  test("storage_full at the grant names no image and needs the person", async () => {
    // The hub refuses the grant by the size alone: the bytes are never sent.
    const bytes = Uint8Array.from({ length: ACCOUNT_BYTES + 1 }, (_, i) => (i * 7919) % 251);
    const pictures = [{ bytes, width: 16, height: 16 }];
    const { run } = publisher(await newAccount(), pictures);
    expect(await run(prepared(draftOf(pictures)))).toMatchObject({
      kind: "refused",
      refusal: { code: "storage_full" },
    });
  });
});

describe("the edges of a draft", () => {
  const alt = (clusters: number) => "é".normalize("NFC").repeat(clusters);

  test("alt text of 1500 grapheme clusters is published, 1501 is refused by the draft check", async () => {
    await publishes([{ bytes: png(8, 8, 90), width: 8, height: 8, altText: alt(1500) }]);
    expect(
      preparePost(
        crypto,
        draftOf([{ bytes: png(8, 8, 91), width: 8, height: 8, altText: alt(1501) }]),
      ),
    ).toEqual({ ok: false, fault: { code: "too_long", block: 1 } });
  });

  test("32 blocks are published, 33 are refused by the draft check", async () => {
    const pictures = Array.from({ length: 31 }, (_, i) => ({
      bytes: png(4, 4, 200 + i),
      width: 4,
      height: 4,
    }));
    await publishes(pictures);
    const over = preparePost(crypto, draftOf(pictures, ["One.", "Two."]));
    expect(over).toMatchObject({ ok: false, fault: { code: "over_limit" } });
  });

  test("the aspect rule at its edge: 18 by 22 is 4:5, 19 by 23 is not", async () => {
    await publishes([{ bytes: png(18, 22, 92), width: 18, height: 22, aspectRatio: 2 }]);
    expect(
      preparePost(
        crypto,
        draftOf([{ bytes: png(19, 23, 93), width: 19, height: 23, aspectRatio: 2 }]),
      ),
    ).toEqual({ ok: false, fault: { code: "aspect_mismatch", block: 1 } });
  });

  test("a rotated JPEG is published with its size after the orientation", async () => {
    // 16 by 12 stored, turned a quarter by its EXIF orientation: 12 by 16, 3:4.
    await publishes([
      {
        bytes: jpegOriented(jpeg(), 6),
        mediaType: "image/jpeg",
        width: 12,
        height: 16,
        aspectRatio: 3,
      },
    ]);
  });
});

/** Sends an upload's headers with its full Content-Length and half its body, then closes. */
function halfUpload(url: URL, headers: Headers, body: Uint8Array): Promise<void> {
  return new Promise((resolve) => {
    const request = httpRequest(url, {
      method: "POST",
      headers: { ...Object.fromEntries(headers), "Content-Length": String(body.length) },
    });
    request.on("error", () => resolve());
    request.write(body.subarray(0, Math.floor(body.length / 2)), () => {
      // Let the provider read the half before the connection closes.
      setImmediate(() => {
        request.destroy();
        resolve();
      });
    });
  });
}

/** An upload that sends its headers and one byte, and stays open until destroyed. */
function openUpload(url: URL, grant: string, body: Uint8Array) {
  return new Promise<{ destroy(): void }>((resolve) => {
    const request = httpRequest(url, {
      method: "POST",
      headers: {
        "Whitespace-Grant": grant,
        "Content-Type": "application/octet-stream",
        "Content-Length": String(body.length),
      },
    });
    request.on("error", () => undefined);
    request.write(body.subarray(0, 1), () => resolve({ destroy: () => request.destroy() }));
  });
}
