// `publishImageStory`, and `publishVideoStory` where it differs, against a fake hub and provider: what is refused
// before any request, what each answer comes to, an abort inside a request,
// what a retry sends again, and the time window. The answers to the upload
// itself are the shared `OriginalUpload`, which `publish.test.ts` covers.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createApiClient } from "@whitespace/api-client";
import {
  fromBase64,
  fromHex,
  type ImageStoryOptions,
  loadCrypto,
  type MediaStoryResult,
  publishApprovedStory,
  publishImageStory,
  publishVideoStory,
  type Session,
  toHex,
  unixSeconds,
  type VerifiedStory,
  type VideoStoryOptions,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { loadFixture } from "./helpers.ts";
import { avifClaiming, png } from "./png.ts";
import { hubUrl, problem, type Request, World } from "./world.ts";

const START = 1_800_000_000;
const GRANT = "POST /media/grants";
const UPLOAD = "POST provider:/v1/uploads";
const REGISTER = "PUT /media/manifests/";
const PUBLISH = "PUT /stories/";

let crypto: WhitespaceCrypto;
let session: Session;

beforeAll(async () => {
  crypto = await loadCrypto();
  const fixture = loadFixture();
  session = crypto.generateSession(fixture.account, fixture.hubRootKey);
});

/** The fake hub of the post tests, which also takes every story. */
class StoryWorld extends World {
  override answer(request: Request): Response {
    const story = request.url.match(/^\/stories\/([0-9a-f]{66})$/);
    if (story === null || request.method !== "PUT") return super.answer(request);
    return new Response(JSON.stringify({ story_id: story[1], publication: "AQID" }), {
      status: 201,
      headers: { "Content-Type": "application/json" },
    });
  }
}

const image = png(9, 16, 1);
const poster = new Uint8Array(
  readFileSync(join(__dirname, "../../../crates/ws-video/tests/fixtures/portrait.jpg")),
);

function draft(bytes = image) {
  return {
    contentId: crypto.contentId(bytes),
    size: bytes.length,
    mediaType: "image/png",
    width: 9,
    height: 16,
    aspectRatio: 4 as const,
  };
}

function publish(world: World, over: Partial<ImageStoryOptions> = {}): Promise<MediaStoryResult> {
  return publishImageStory({
    crypto,
    session,
    client: createApiClient({ baseUrl: hubUrl, signer: session.signer(), fetch: world.fetch }),
    fetch: world.fetch,
    clock: () => unixSeconds(world.now),
    image: draft(),
    bytes: async () => image,
    ...over,
  });
}

/** The id of a draft that the other side approved. */
const APPROVED = "2e".repeat(33);

/** Runs the approved draft of a story that shows `content`. */
function runApproved(world: World, content: VerifiedStory["content"]) {
  const approved: VerifiedStory = {
    storyIdText: APPROVED,
    accountText: "",
    cameBackAt: null,
    ...{ createdAt: unixSeconds(1), receivedAt: unixSeconds(1), publishedAt: unixSeconds(1) },
    expiresAt: unixSeconds(1),
    language: "en",
    paidPartnership: true,
    content,
    words: content.kind === "text" ? null : { place: "top", text: "At dawn." },
    mentioned: "0a".repeat(16),
    hasMention: true,
  };
  const client = createApiClient({
    ...{ baseUrl: hubUrl, signer: session.signer(), fetch: world.fetch },
  });
  return publishApprovedStory({
    ...{ crypto, session, client, fetch: world.fetch, approved },
    clock: () => unixSeconds(world.now),
  });
}

/** The value a next call continues from. */
function resumable(result: MediaStoryResult) {
  if (result.kind === "published") throw new Error(result.kind);
  return result.resumable;
}

/** What a result comes to, in one word. */
function outcome(result: Awaited<ReturnType<typeof runApproved>>): string {
  switch (result.kind) {
    case "refused":
      return result.refusal.code;
    case "retry":
      return `retry ${result.reason} ${result.after}`;
    default:
      return result.kind;
  }
}

test("a draft the hub would refuse is refused before any request", async () => {
  const square = png(16, 16, 1);
  const text = new TextEncoder().encode("not a picture");
  const cases: [string, Partial<ImageStoryOptions>, string][] = [
    [
      "a ratio of 1:1",
      { image: { ...draft(), aspectRatio: 1, width: 9, height: 9 } },
      "aspect_mismatch",
    ],
    ["a stated size that is not 9:16", { image: { ...draft(), width: 16 } }, "aspect_mismatch"],
    [
      "a header that states another size",
      { image: draft(square), bytes: async () => square },
      "aspect_mismatch",
    ],
    ["bytes of no image", { image: draft(text), bytes: async () => text }, "image_malformed"],
    ["words of 121 characters", { words: { place: "top", text: "a".repeat(121) } }, "too_long"],
    ["an alt text of a space", { image: { ...draft(), altText: " " } }, "invalid_format"],
  ];
  for (const [label, over, code] of cases) {
    const world = new StoryWorld(START);
    expect([label, outcome(await publish(world, over)), world.requests.length]).toEqual([
      label,
      code,
      0,
    ]);
  }
});

test("a story with an AVIF that the hub could not read goes out once, with the JPEG", async () => {
  const world = new StoryWorld(START);
  const file = avifClaiming(9, 16, 1);
  const avif = { ...draft(file), mediaType: "image/avif" };
  world.once(REGISTER, () =>
    problem(503, "scan_failed", { objects: [crypto.contentIdText(file)] }),
  );
  const hasOther = () => true;
  const refused = await publish(world, { image: avif, bytes: async () => file, hasOther });
  expect(outcome(refused)).toBe("scan_failed");
  const sent = await publish(world, { resumable: resumable(refused) });
  expect(outcome(sent)).toBe("published");
  expect(world.sent(PUBLISH)).toHaveLength(1);
  expect(world.sent(UPLOAD)).toHaveLength(2);
});

describe("a video story", () => {
  const file = png(1, 1, 9);
  const send = (world: World, size = [180, 320], over: Partial<VideoStoryOptions> = {}) => {
    const [width = 0, height = 0] = size;
    return publishVideoStory({
      crypto,
      session,
      client: createApiClient({ baseUrl: hubUrl, signer: session.signer(), fetch: world.fetch }),
      fetch: world.fetch,
      clock: () => unixSeconds(world.now),
      video: {
        ...{ contentId: crypto.contentId(file), size: file.length, durationMillis: 1500 },
        ...{ width, height },
        ...{ poster: crypto.contentId(poster), posterSize: poster.length },
      },
      bytes: async (id) => (id === crypto.contentIdText(poster) ? poster : file),
      ...over,
    });
  };

  test("of another shape than the frame, or with a poster of another size, is refused before any request", async () => {
    const world = new StoryWorld(START);
    const unread = { bytes: () => Promise.reject(new Error("read")) };
    for (const size of [
      [320, 180],
      [180, 322],
    ]) {
      expect(outcome(await send(world, size, unread))).toBe("aspect_mismatch");
    }
    expect(outcome(await send(world, [360, 640]))).toBe("aspect_mismatch");
    expect(world.requests).toEqual([]);
  });

  test("runs once its draft was approved, with what the provider holds already", async () => {
    const world = new StoryWorld(START);
    const film: VerifiedStory["content"] = {
      ...{ kind: "video", typeCode: 3, text: null, title: null, aspectRatio: null },
      ...{ recordingOriginal: crypto.contentIdText(file), recordingSize: file.length },
      ...{ durationMs: 1500, width: 180, height: 320, altText: null },
      ...{ imageOriginal: crypto.contentIdText(poster), imageSize: poster.length },
      ...{ imageMediaType: "image/jpeg", imageLocations: ["07".repeat(32)] },
    };
    // This package signs no other type for a poster.
    const other = await runApproved(world, { ...film, imageMediaType: "image/png" });
    expect(outcome(other)).toBe("unsupported_block");
    expect(world.requests).toEqual([]);
    expect((await runApproved(world, film)).kind).toBe("published");
    expect(world.sent(REGISTER)).toHaveLength(1);
    expect(world.sent(GRANT)).toEqual([]);
  });

  test("another draft of its part sends what is new, and what the provider lost since", async () => {
    const world = new StoryWorld(START);
    const part = { request: "1f".repeat(16), number: 2, part: 1 };
    const next = async (picture: Uint8Array, resumable?: VideoStoryOptions["resumable"]) => {
      const before = world.sent(UPLOAD).length;
      const result = await send(world, [180, 320], {
        ...{ part, ...(resumable !== undefined && { resumable }) },
        video: {
          ...{ contentId: crypto.contentId(file), size: file.length, durationMillis: 1500 },
          ...{ width: 180, height: 320 },
          ...{ poster: crypto.contentId(picture), posterSize: picture.length },
        },
        bytes: async (id) => (id === crypto.contentIdText(file) ? file : picture),
      });
      if (result.kind !== "submitted") throw new Error(outcome(result));
      return [result.resumable, world.sent(UPLOAD).length - before] as const;
    };
    const [first, both] = await next(poster);
    expect(both).toBe(2);
    const [second, picture] = await next(new Uint8Array([...poster, 0]), first);
    expect(picture).toBe(1);
    world.once(REGISTER, () =>
      problem(422, "objects_missing", { objects: [crypto.contentIdText(file)] }),
    );
    const [, lost] = await next(new Uint8Array([...poster, 0]), second);
    expect(lost).toBe(1);
    expect(world.drafts).toHaveLength(3);
  });

  test("goes on after a broken line and the hub's check with what the provider does not hold yet", async () => {
    const world = new StoryWorld(START);
    const progress: string[] = [];
    const onProgress: VideoStoryOptions["onProgress"] = (told) =>
      progress.push(`${told.stage} ${told.heldBytes}`);
    world.once(UPLOAD, (request) => world.answer(request));
    world.once(UPLOAD, () => Promise.reject(new TypeError("broken")));
    const broken = await send(world);
    expect(outcome(broken)).toBe("retry network null");
    world.once(REGISTER, () => problem(409, "scan_pending", {}, { "Retry-After": "4" }));
    const checked = await send(world, undefined, { resumable: resumable(broken) });
    expect(outcome(checked)).toBe("retry scan_pending 4");
    const rest = { resumable: resumable(checked), onProgress };
    world.once(PUBLISH, (request) => {
      progress.push("PUT");
      return world.answer(request);
    });
    expect((await send(world, undefined, rest)).kind).toBe("published");
    // The app offers no "Stop" from "publishing" on, so it comes before the request.
    const all = file.length + poster.length;
    expect(progress).toEqual([`registering ${all}`, `publishing ${all}`, "PUT"]);
    expect(world.sent(UPLOAD)).toHaveLength(3);
    expect(world.objects.size).toBe(2);
    expect(world.sent(PUBLISH)).toHaveLength(1);
  });

  test("is sent again as it is after a scan that failed", async () => {
    const world = new StoryWorld(START);
    const objects = [crypto.contentIdText(file)];
    world.once(REGISTER, () => problem(503, "scan_failed", { objects }));
    const failed = await send(world);
    expect(outcome(failed)).toBe("retry unavailable 5");
    const sent = await send(world, undefined, { resumable: resumable(failed) });
    expect(sent.kind).toBe("published");
    expect(world.sent(UPLOAD)).toHaveLength(2);
  });

  test("sends only its picture again when the provider lost that alone", async () => {
    const world = new StoryWorld(START);
    const objects = [crypto.contentIdText(poster)];
    world.once(REGISTER, () => problem(409, "objects_missing", { objects }));
    expect((await send(world)).kind).toBe("published");
    const sizes = world.sent(UPLOAD).map(({ body }) => body?.length);
    expect(sizes).toEqual([file.length, poster.length, poster.length]);
  });
});

// The last column: whether the signed story stays, because the hub may hold it.
test.each([
  [GRANT, 409, "storage_full", "storage_full", false],
  [REGISTER, 422, "image_location_metadata", "image_location_metadata", false],
  [REGISTER, 503, "unavailable", "retry unavailable 7", false],
  [PUBLISH, 401, "expired", "device_clock", true],
  [PUBLISH, 403, "wrong_signer", "device_not_accepted", true],
  [PUBLISH, 409, "manifest_mismatch", "manifest_mismatch", false],
  [PUBLISH, 409, "media_not_scanned", "media_not_scanned", false],
  [PUBLISH, 409, "story_deleted", "story_deleted", true],
  [PUBLISH, 422, "new_code", "unexpected", true],
  [PUBLISH, 422, "not_yet_valid", "device_clock", false],
  [PUBLISH, 429, "rate_limited", "retry rate_limited 7", true],
])("%s answers %i %s: %s", async (match, status, code, expected, kept) => {
  const world = new StoryWorld(START);
  world.once(match, () => problem(status, code, {}, { "Retry-After": "7" }));
  const result = await publish(world);
  expect(outcome(result)).toBe(expected);
  expect(resumable(result).story !== null).toBe(kept);
});

test.each([GRANT, UPLOAD, REGISTER, PUBLISH])(
  "an abort inside %s ends the call, and the next one goes on from there",
  async (match) => {
    const world = new StoryWorld(START);
    const controller = new AbortController();
    // Answers only through the signal the request was given.
    world.once(match, ({ init }) => {
      const answer = new Promise<Response>((_, reject) => {
        init.signal?.addEventListener("abort", () => reject(new DOMException("x", "AbortError")));
      });
      controller.abort();
      return answer;
    });
    const stopped = await publish(world, { signal: controller.signal });
    expect(stopped.kind).toBe("aborted");
    const next = await publish(world, { resumable: resumable(stopped) });
    expect(next.kind).toBe("published");
    expect(world.sent(match)).toHaveLength(2);
    expect(world.sent(UPLOAD)).toHaveLength(match === UPLOAD ? 2 : 1);
  },
);

test("after a lost answer the same manifest and story go again, and no upload", async () => {
  for (const match of [REGISTER, PUBLISH]) {
    const world = new StoryWorld(START);
    world.lose(match);
    const lost = await publish(world);
    expect([match, outcome(lost)]).toEqual([match, "retry network null"]);
    const next = await publish(world, { resumable: resumable(lost) });
    expect([match, next.kind]).toEqual([match, "published"]);
    const [first, second, ...more] = world.sent(match);
    expect(second?.url).toBe(first?.url);
    expect(second?.body).toEqual(first?.body);
    expect(more).toEqual([]);
    expect(world.sent(UPLOAD)).toHaveLength(1);
  }
});

test("a story the hub finds too old is signed anew once, then the call ends", async () => {
  const world = new StoryWorld(START);
  for (let i = 0; i < 2; i += 1) {
    world.once(PUBLISH, () => {
      world.now += 1;
      return problem(422, "expired");
    });
  }
  const result = await publish(world);
  expect(outcome(result)).toBe("expired");
  const ids = (match: string) => new Set(world.sent(match).map((request) => request.url)).size;
  expect([ids(REGISTER), ids(PUBLISH), world.sent(PUBLISH).length]).toEqual([2, 2, 2]);
  // The next call signs a third and still uploads nothing.
  expect((await publish(world, { resumable: resumable(result) })).kind).toBe("published");
  expect([ids(PUBLISH), world.sent(UPLOAD).length]).toEqual([3, 1]);
});

test("a manifest that grew too old before its story was signed is replaced", async () => {
  const world = new StoryWorld(START);
  world.lose(REGISTER);
  const lost = await publish(world);
  world.now += 600;
  expect((await publish(world, { resumable: resumable(lost) })).kind).toBe("published");
  // The first manifest twice, then the one the story names.
  const [first, second, third] = world.sent(REGISTER).map((request) => request.url);
  expect([second === first, third === undefined, third === first]).toEqual([true, false, false]);
  expect(world.sent(UPLOAD)).toHaveLength(1);
});

test("a call that signs anew and then uploads for longer than a manifest is fresh publishes", async () => {
  const world = new StoryWorld(START);
  world.once(REGISTER, () => problem(409, "scan_pending"));
  const checked = await publish(world);
  // The upload hold ended, and the manifest is too old.
  world.now += 22_000;
  world.once(REGISTER, () => problem(422, "expired"));
  world.once(REGISTER, () =>
    problem(409, "objects_missing", { objects: [crypto.contentIdText(image)] }),
  );
  world.once(UPLOAD, (request) => {
    world.now += 400;
    return world.answer(request);
  });
  world.once(REGISTER, () => problem(422, "expired"));
  expect(outcome(await publish(world, { resumable: resumable(checked) }))).toBe("published");
  expect(world.sent(UPLOAD)).toHaveLength(2);
});

// 86,400 seconds less twice the skew: the device signed with a clock ahead of
// the hub's by the skew and is behind it by the skew now.
test("a story that may have been published and ended 85,800 seconds later is never published again", async () => {
  const world = new StoryWorld(START);
  world.lose(PUBLISH);
  let last = await publish(world);
  world.now += 85_800;
  for (let i = 0; i < 2; i += 1) {
    world.once(PUBLISH, () => problem(422, "expired"));
    last = await publish(world, { resumable: resumable(last) });
    expect(outcome(last)).toBe("expired");
  }
  expect(new Set(world.sent(PUBLISH).map((request) => request.url)).size).toBe(1);
  expect(world.sent(REGISTER)).toHaveLength(1);
});

test("an original the provider lost is uploaded again once", async () => {
  const world = new StoryWorld(START);
  const missing = () => problem(409, "objects_missing", { objects: [crypto.contentIdText(image)] });
  world.once(REGISTER, missing);
  expect((await publish(world)).kind).toBe("published");
  expect(world.sent(UPLOAD)).toHaveLength(2);
  const gone = new StoryWorld(START);
  gone.once(REGISTER, missing);
  gone.once(REGISTER, missing);
  expect(outcome(await publish(gone))).toBe("objects_missing");
  expect(gone.sent(UPLOAD)).toHaveLength(2);
  // Lost between two calls: the second one reads the bytes again.
  const later = new StoryWorld(START);
  later.lose(REGISTER);
  const lost = await publish(later);
  later.once(REGISTER, missing);
  expect((await publish(later, { resumable: resumable(lost) })).kind).toBe("published");
  expect(later.sent(UPLOAD)).toHaveLength(2);
});

test("a provider the hub no longer takes is left in the same call, once", async () => {
  const moved = () => problem(422, "unsupported_location");
  const world = new StoryWorld(START);
  world.once(REGISTER, moved);
  expect((await publish(world)).kind).toBe("published");
  expect(world.sent(GRANT)).toHaveLength(2);
  const again = new StoryWorld(START);
  again.once(REGISTER, moved);
  again.once(REGISTER, moved);
  expect(outcome(await publish(again))).toBe("unsupported_location");
});

test("a value of another image or device key is ignored", async () => {
  const other = png(9, 16, 2);
  const fixture = loadFixture();
  const cases: Partial<ImageStoryOptions>[] = [
    { image: draft(other), bytes: async () => other },
    { session: crypto.generateSession(fixture.account, fixture.hubRootKey) },
  ];
  for (const over of cases) {
    const world = new StoryWorld(START);
    world.lose(PUBLISH);
    const lost = resumable(await publish(world));
    expect((await publish(world, { ...over, resumable: lost })).kind).toBe("published");
    expect(world.sent(PUBLISH)[1]?.url).not.toBe(world.sent(PUBLISH)[0]?.url);
  }
});

test("the hub is told for which partnership a story counts", async () => {
  const world = new StoryWorld(START);
  const partnership = "0b".repeat(16);
  expect((await publish(world, { partnership })).kind).toBe("published");
  const bodies = world.sent(PUBLISH).map(({ body }) => new TextDecoder().decode(body ?? undefined));
  expect(bodies.map((body) => JSON.parse(body).partnership)).toEqual([partnership]);
});

describe("the part of a collaboration", () => {
  const request = "1f".repeat(16);
  const SUBMIT = `POST /collaborations/requests/${request}/drafts`;
  const part = { request, number: 2, part: 1 };

  test("goes to the other side alone, and again as it was signed after a lost answer", async () => {
    const world = new StoryWorld(START);
    world.lose(SUBMIT);
    const lost = await publish(world, { part, mention: "0a".repeat(16) });
    expect(outcome(lost)).toBe("retry network null");
    // Days later: what the other side is to approve does not grow too old.
    world.now += 600;
    const over = { part, resumable: resumable(lost) };
    expect(outcome(await publish(world, over))).toBe("submitted");
    const [first, second] = world.drafts.map(({ body }) => body);
    expect(first).toMatchObject({ number: 2, part: 1, mention: expect.any(String) });
    expect(second).toEqual(first);
    expect(world.sent(PUBLISH)).toEqual([]);
  });

  test("runs once it was approved, with what the provider holds already", async () => {
    const world = new StoryWorld(START);
    const { contentId: original, size, mediaType } = draft();
    const photo: VerifiedStory["content"] = {
      kind: "image",
      manifestIdText: "",
      imageOriginal: toHex(original),
      aspectRatio: 4,
      altText: "The door.",
      imageSize: size,
      imageMediaType: mediaType,
      imageLocations: ["07".repeat(32)],
    };
    for (const content of [photo, { kind: "text", text: "At dawn." } as const]) {
      expect((await runApproved(world, content)).kind).toBe("published");
    }
    const sent = world.sent(PUBLISH).map(({ body }) => new TextDecoder().decode(body ?? undefined));
    for (const body of sent) {
      expect(JSON.parse(body)).toMatchObject({ draft: APPROVED, mention: expect.any(String) });
    }
    expect(sent).toHaveLength(2);
    expect(world.sent(REGISTER)).toHaveLength(1);
    expect(world.sent(GRANT)).toEqual([]);

    // A lost file, and an account that uploads elsewhere now: nothing goes up again.
    for (const code of ["objects_missing", "unsupported_location"]) {
      const gone = new StoryWorld(START);
      gone.once(REGISTER, () => problem(422, code, { objects: [toHex(original)] }));
      expect(outcome(await runApproved(gone, photo))).toBe(code);
      expect(gone.sent(GRANT)).toEqual([]);
    }
  });
});

describe("a story by an organisation", () => {
  const organisation = "0e".repeat(16);
  /** A device to which the hub shares another voice key at each question, with the hub's time. */
  const speaking = (world: World) => {
    const keyIds: string[] = [];
    const voice = async () => {
      const key = crypto.generateVoiceKey(fromHex(organisation));
      keyIds.push(toHex(key.keyId));
      return { session: key.session(session), createdAt: unixSeconds(world.now - 40) };
    };
    return { keyIds, over: { organisation, voice } };
  };
  /** The key and the time that each signed value names. */
  const signed = (world: World, match: string, field: "manifest" | "story") =>
    world.sent(match).map(({ body }) => {
      const sent: Record<string, string> = JSON.parse(new TextDecoder().decode(body ?? undefined));
      return toHex(fromBase64(sent[field] ?? ""));
    });

  test("is signed by its key at the hub's time, and its account takes the upload", async () => {
    const world = new StoryWorld(START);
    const { keyIds, over } = speaking(world);
    expect((await publish(world, over)).kind).toBe("published");
    expect(keyIds).toHaveLength(1);
    const [manifest] = signed(world, REGISTER, "manifest");
    const [story] = signed(world, PUBLISH, "story");
    for (const envelope of [manifest, story]) {
      expect(envelope).toContain(keyIds[0]);
      expect(envelope).toContain(organisation);
      expect(envelope).toContain((START - 40).toString(16).padStart(16, "0"));
    }
    const media = world.requests.filter(({ url }) => url.startsWith("/media/"));
    expect(media).toHaveLength(2);
    for (const { url } of media) expect(url).toContain(`?organisation=${organisation}`);
  });

  test("after a key that ended, the publication goes again with the one that took its place", async () => {
    const world = new StoryWorld(START);
    const { keyIds, over } = speaking(world);
    world.once(PUBLISH, () => problem(403, "wrong_signer"));
    expect((await publish(world, over)).kind).toBe("published");
    expect(signed(world, REGISTER, "manifest").at(-1)).toContain(keyIds[1]);
    expect(signed(world, PUBLISH, "story").at(-1)).toContain(keyIds[1]);
    expect(world.sent(UPLOAD)).toHaveLength(1);
  });

  test("goes on with a new key over a manifest of its own", async () => {
    const world = new StoryWorld(START);
    const { keyIds, over } = speaking(world);
    world.once(REGISTER, () => problem(409, "scan_pending"));
    const checked = await publish(world, over);
    const next = await publish(world, { ...over, resumable: resumable(checked) });
    expect(next.kind).toBe("published");
    expect(signed(world, REGISTER, "manifest").at(-1)).toContain(keyIds[1]);
    expect(world.sent(UPLOAD)).toHaveLength(1);
  });

  test("a key that the hub refuses twice, or that the device lacks, stops it", async () => {
    const twice = new StoryWorld(START);
    for (let i = 0; i < 2; i += 1) twice.once(PUBLISH, () => problem(403, "wrong_signer"));
    const refused = await publish(twice, speaking(twice).over);
    const none = await publish(new StoryWorld(START), { organisation, voice: async () => null });
    for (const result of [refused, none]) {
      expect(outcome(result)).toBe("voice_key_ended");
      expect(resumable(result).story).toBeNull();
    }
  });
});
