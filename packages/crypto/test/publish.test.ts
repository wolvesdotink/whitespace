// Publishing a post with images against a fake hub and provider: every
// answer the binding and the API describe ends in a typed result, and every
// run that stopped, for whatever reason, converges when run again.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createApiClient, postProblemCodes } from "@whitespace/api-client";
import {
  type Abandoned,
  abandonPost,
  type Clock,
  fromBase64,
  fromHex,
  loadCrypto,
  MemoryPendingStore,
  type PendingPost,
  type PostDraft,
  type PublishResult,
  preparePost,
  publishPost,
  revisePost,
  type SavePending,
  type Session,
  toHex,
  unixSeconds,
  type Voice,
  type WhitespaceCrypto,
} from "../src/index.ts";
import {
  HUB_REQUEST_TIMEOUT_SECS,
  isSafeAddress,
  LATE_REQUEST_SECS,
  type PlacedDraft,
  POST_SETTLED_SECS,
} from "../src/publish.ts";
import { Drafts } from "./drafts.ts";
import { loadFixture } from "./helpers.ts";
import { hubUrl, problem, World } from "./world.ts";

const fixture = loadFixture();
const now = fixture.now;
const clock: Clock = () => now;

let crypto: WhitespaceCrypto;
let session: Session;
beforeAll(async () => {
  crypto = await loadCrypto();
  session = crypto.generateSession(fixture.account, fixture.hubRootKey);
});

/** Bytes that stand for an image: the fake provider does not scan. */
function picture(seed: number, size = 300): Uint8Array {
  return Uint8Array.from({ length: size }, (_, i) => (seed * 31 + i) % 251);
}

const first = picture(1);
const second = picture(2, 500);

function draftWith(images: readonly Uint8Array[], text = "Two pictures."): PostDraft {
  return {
    blocks: [
      { kind: "text", text },
      ...images.map((bytes) => ({
        kind: "image" as const,
        image: {
          contentId: crypto.contentId(bytes),
          size: bytes.length,
          mediaType: "image/png",
          width: 800,
          height: 1000,
          aspectRatio: 2 as const,
          altText: "A pattern.",
        },
      })),
    ],
    language: "en",
  };
}

function prepared(draft: PlacedDraft = draftWith([first, second])): PendingPost {
  const result = preparePost(crypto, draft);
  if (!result.ok) throw new Error(`the draft is refused: ${result.fault.code}`);
  return result.pending;
}

interface Harness {
  world: World;
  drafts: Drafts;
  /** Every value the store kept, in order. */
  saved: PendingPost[];
  /** Puts `pending` in the store, as the app does with the value it runs, and publishes it. */
  run: (pending: PendingPost, signal?: AbortSignal) => Promise<PublishResult>;
  /** Publishes what the store holds now, as a second tab or a second call does. */
  again: () => Promise<PublishResult>;
  /** Abandons what the store holds now, or `pending` once put in the store. */
  abandon: (pending?: PendingPost) => Promise<Abandoned>;
  /** Moves the device clock on, for the run, the abandon and the signer. */
  advance: (seconds: number) => void;
  /** Like `run`, with the store's `save` passed through `save`. */
  runWith: (
    pending: PendingPost,
    save: SavePending,
    signal?: AbortSignal,
  ) => Promise<PublishResult>;
}

function harness(
  images: readonly Uint8Array[] = [first, second],
  hubClock: number = now,
  file?: Blob,
  voice?: () => Promise<Voice | null>,
): Harness {
  const world = new World(hubClock);
  const drafts = new Drafts();
  let time: number = now;
  const device: Clock = () => unixSeconds(time);
  const client = createApiClient({
    baseUrl: hubUrl,
    fetch: world.fetch,
    signer: session.signer(device),
  });
  const byId = new Map(images.map((bytes) => [crypto.contentIdText(bytes), bytes]));
  const publish = (pending: PendingPost, signal?: AbortSignal, save: SavePending = drafts.save) =>
    publishPost({
      crypto,
      session,
      client,
      fetch: world.fetch,
      clock: device,
      pending,
      bytes: async (id) => byId.get(id) ?? file ?? new Uint8Array(),
      save,
      ...(signal !== undefined && { signal }),
      ...(voice !== undefined && { voice }),
    });
  return {
    world,
    drafts,
    saved: drafts.saved,
    run: (pending, signal) => publish(drafts.put(pending), signal),
    again: () => publish(drafts.current()),
    abandon: (pending) =>
      abandonPost({
        client,
        clock: device,
        pending: pending === undefined ? drafts.current() : drafts.put(pending),
        save: drafts.save,
      }),
    advance: (seconds) => {
      time += seconds;
    },
    runWith: (pending, save, signal) => publish(drafts.put(pending), signal, save),
  };
}

function expectPublished(result: PublishResult): Extract<PublishResult, { kind: "published" }> {
  if (result.kind !== "published")
    throw new Error(`expected published, got ${JSON.stringify(result)}`);
  return result;
}

/** One manifest, one post, each image uploaded once, and nothing else at the hub. */
function expectConverged(world: World): void {
  expect(world.manifests.size).toBe(1);
  expect(world.posts.size).toBe(1);
  expect(world.objects.size).toBe(2);
  expect(new Set(world.sent("PUT /media/manifests/").map((r) => r.url)).size).toBe(1);
  expect(new Set(world.sent("PUT /posts/").map((r) => r.url)).size).toBe(1);
}

test("a post with two images is uploaded, registered and published", async () => {
  const world = new World(now);
  const drafts = new Drafts();
  const saved = drafts.saved;
  const progress: string[] = [];
  const result = expectPublished(
    await publishPost({
      crypto,
      session,
      client: createApiClient({
        baseUrl: hubUrl,
        fetch: world.fetch,
        signer: session.signer(clock),
      }),
      fetch: world.fetch,
      clock,
      pending: drafts.put(prepared()),
      bytes: async (id) => (id === crypto.contentIdText(first) ? first : second),
      save: drafts.save,
      onProgress: (p) =>
        progress.push(`${p.stage} ${p.held}/${p.total} ${p.heldBytes}/${p.totalBytes}`),
    }),
  );
  expect(world.requests.map((r) => `${r.method} ${r.url.replace(/[0-9a-f]{66}/, "{id}")}`)).toEqual(
    [
      "POST /media/grants",
      "POST provider:/v1/uploads",
      "POST /media/grants",
      "POST provider:/v1/uploads",
      "PUT /media/manifests/{id}",
      "PUT /posts/{id}",
    ],
  );
  expect(world.objects.get(crypto.contentIdText(second))).toEqual(second);
  expect(result.postId).toBe(result.pending.post?.id);
  expectConverged(world);
  // The signed manifest and post were kept before they were sent.
  const manifestPut = world.requests.findIndex((r) => r.url.startsWith("/media/manifests/"));
  expect(saved.some((value) => value.manifest !== null && !value.manifest.registered)).toBe(true);
  expect(manifestPut).toBeGreaterThan(0);
  expect(progress[0]).toBe("uploading 0/2 0/800");
  expect(progress).toContain("registering 2/2 800/800");
  expect(progress.at(-1)).toBe("publishing 2/2 800/800");
});

test("every upload goes to the provider with no credentials, referrer or redirect", async () => {
  const { world, run } = harness();
  expectPublished(await run(prepared()));
  for (const request of world.sent("POST provider:")) {
    expect(request.init.credentials).toBe("omit");
    expect(request.init.referrerPolicy).toBe("no-referrer");
    expect(request.init.redirect).toBe("error");
    const headers = new Headers(request.init.headers);
    expect([...headers.keys()].sort()).toEqual(["content-type", "whitespace-grant"]);
    expect(headers.get("content-type")).toBe("application/octet-stream");
  }
});

describe("a video and a sound", () => {
  const tone = picture(3);
  const film = new Blob([picture(4, 900).slice()]);
  const cover = picture(5);
  const recordings = async (): Promise<PostDraft> => ({
    blocks: [
      {
        kind: "video",
        video: {
          contentId: crypto.contentId(new Uint8Array(await film.arrayBuffer())),
          size: film.size,
          width: 1280,
          height: 720,
          durationMillis: 1500,
          altText: "A harbour.",
          poster: crypto.contentId(first),
          posterSize: first.length,
        },
      },
      {
        kind: "sound",
        sound: {
          contentId: crypto.contentId(tone),
          size: tone.length,
          durationMillis: 900,
          title: "Bells",
          cover: { contentId: crypto.contentId(cover), size: cover.length, altText: "A tower." },
        },
      },
    ],
  });
  const uploads = (world: World) => world.sent("POST provider:/v1/uploads");

  test("the file goes as it lies on the disk, and nothing goes twice while the hub checks it", async () => {
    const { world, run, again } = harness([first, tone, cover], now, film);
    world.once("PUT /media/manifests/", () =>
      problem(409, "scan_pending", {}, { "Retry-After": "4" }),
    );
    expect(await run(prepared(await recordings()))).toMatchObject({
      kind: "retry",
      reason: "scan_pending",
      after: 4,
      pending: { manifest: { registered: false, sentAt: null } },
    });
    expectPublished(await again());
    expect(uploads(world)).toHaveLength(4);
    expect(uploads(world)[0]?.init.body).toBe(film);
    expect(world.objects.get(crypto.contentIdText(cover))).toEqual(cover);
  });

  test("after a broken line the file starts again under a grant with all its time", async () => {
    const { world, run, again } = harness([first, tone, cover], now, film);
    world.once("POST provider:/v1/uploads", () => Promise.reject(new TypeError("broken")));
    expect(await run(prepared(await recordings()))).toMatchObject({ reason: "network" });
    expectPublished(await again());
    const [broken, whole] = uploads(world).map(({ init }) => new Headers(init.headers));
    expect(whole?.get("whitespace-grant")).not.toBe(broken?.get("whitespace-grant"));
    expect(world.objects.size).toBe(4);
  });

  test.each([
    ["the line breaks", () => Promise.reject(new TypeError("broken"))],
    ["the provider refuses it", () => problem(403, "expired")],
  ])("a file that outlasts its grant is not sent again by itself: %s", async (_, answer) => {
    const { world, run, advance } = harness([first, tone, cover], now, film);
    world.once("POST provider:/v1/uploads", () => {
      advance(900);
      return answer();
    });
    expect(await run(prepared(await recordings()))).toMatchObject({
      kind: "refused",
      refusal: { code: "upload_too_slow" },
    });
    expect(uploads(world)).toHaveLength(1);
  });
});

describe("a lost answer at any step converges on the next run", () => {
  for (const step of [
    "POST /media/grants",
    "POST provider:/v1/uploads",
    "PUT /media/manifests/",
    "PUT /posts/",
  ]) {
    test(step, async () => {
      const { world, saved, run } = harness();
      world.lose(step);
      const stopped = await run(prepared());
      if (step.includes("provider:")) {
        // The run asks the provider at once, which holds the object.
        expectPublished(stopped);
        expect(world.sent("HEAD provider:")).toHaveLength(1);
      } else {
        expect(stopped).toMatchObject({ kind: "retry", reason: "network" });
        // The app keeps what `save` got last, and runs again from it.
        expectPublished(await run(saved.at(-1) ?? prepared()));
      }
      expectConverged(world);
      // No object went to the provider twice.
      expect(world.sent("POST provider:/v1/uploads")).toHaveLength(2);
    });
  }

  test("a run that stopped with nothing saved after the upload sends no bytes again", async () => {
    const { world, saved, run } = harness([first]);
    world.lose("POST provider:/v1/uploads");
    world.lose("HEAD provider:");
    expect(await run(prepared(draftWith([first])))).toMatchObject({
      kind: "retry",
      reason: "network",
    });
    const last = saved.at(-1);
    expect(last?.uploads[crypto.contentIdText(first)]).toMatchObject({
      step: "granted",
      sent: true,
    });
    expectPublished(await run(last ?? prepared()));
    expect(world.sent("POST provider:/v1/uploads")).toHaveLength(1);
    expect(world.sent("HEAD provider:")).toHaveLength(2);
  });

  test("running a published post again changes nothing", async () => {
    const { world, run } = harness();
    const once = expectPublished(await run(prepared()));
    const twice = expectPublished(await run(once.pending));
    expect(twice.postId).toBe(once.postId);
    expectConverged(world);
    expect(world.sent("POST /media/grants")).toHaveLength(2);
  });
});

describe("the hub's grant answers", () => {
  test("rate_limited waits as Retry-After says", async () => {
    const { world, run } = harness();
    world.once("POST /media/grants", () =>
      problem(429, "rate_limited", {}, { "Retry-After": "7" }),
    );
    expect(await run(prepared())).toMatchObject({
      kind: "retry",
      reason: "rate_limited",
      after: 7,
    });
  });

  test.each([
    [409, "storage_full"],
    [403, "account_suspended"],
    [403, "account_closed"],
    [403, "device_paused"],
  ])("%i %s needs the person", async (status, code) => {
    const { world, run } = harness();
    world.once("POST /media/grants", () => problem(status, code));
    expect(await run(prepared())).toMatchObject({
      kind: "refused",
      refusal: { code, objects: [], block: null },
    });
  });

  test.each([
    ["the request's key", 401],
    ["the key that signed", 403],
  ])("a device the hub no longer accepts, by %s, is told so", async (_, status) => {
    const { world, run } = harness();
    world.once("POST /media/grants", () => problem(status, "wrong_signer"));
    expect(await run(prepared())).toMatchObject({
      kind: "refused",
      refusal: { code: "device_not_accepted" },
    });
  });

  test.each(["expired", "not_yet_valid"])(
    "a request time outside the hub's window (%s) is the device clock",
    async (code) => {
      const { world, run } = harness();
      world.once("POST /media/grants", () => problem(401, code));
      expect(await run(prepared())).toMatchObject({
        kind: "refused",
        refusal: { code: "device_clock" },
      });
    },
  );

  test("unavailable and hosted_storage_off", async () => {
    const { world, run } = harness();
    world.once("POST /media/grants", () => problem(503, "unavailable", {}, { "Retry-After": "2" }));
    expect(await run(prepared())).toMatchObject({ kind: "retry", reason: "unavailable", after: 2 });
    world.once("POST /media/grants", () => problem(503, "hosted_storage_off"));
    expect(await run(prepared())).toMatchObject({ kind: "retry", reason: "unavailable" });
  });

  test("a grant to a provider in clear text is not used", async () => {
    const { world, run } = harness();
    world.once("POST /media/grants", (request) => {
      const answer = world.answer(request);
      return answer.json().then(
        (body: object) =>
          new Response(JSON.stringify({ ...body, base_url: "http://provider.test" }), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          }),
      );
    });
    expect(await run(prepared())).toMatchObject({
      kind: "refused",
      refusal: { code: "unsafe_address" },
    });
    expect(world.sent("POST provider:")).toHaveLength(0);
  });
});

describe("the provider's upload answers", () => {
  test("grant_in_use then 404 waits, and the third round asks for a new grant", async () => {
    const { world, saved, run } = harness([first]);
    let pending = prepared(draftWith([first]));
    for (const round of [1, 2]) {
      world.once("POST provider:/v1/uploads", () => problem(409, "grant_in_use"));
      expect(await run(pending)).toMatchObject({
        kind: "retry",
        reason: "upload_running",
        after: 5,
      });
      pending = saved.at(-1) ?? pending;
      expect(pending.uploads[crypto.contentIdText(first)]).toMatchObject({
        step: "granted",
        rounds: round,
      });
    }
    world.once("POST provider:/v1/uploads", () => problem(409, "grant_in_use"));
    expectPublished(await run(pending));
    expect(world.sent("POST /media/grants")).toHaveLength(2);
  });

  test("grant_in_use while the provider holds the object is done", async () => {
    const { world, run } = harness([first]);
    world.once("POST provider:/v1/uploads", (request) => {
      world.answer(request);
      return problem(409, "grant_in_use");
    });
    expectPublished(await run(prepared(draftWith([first]))));
    expect(world.sent("POST provider:/v1/uploads")).toHaveLength(1);
  });

  test("an expired grant is replaced, and so is one past its expiry by the device clock", async () => {
    const { world, run } = harness([first]);
    world.once("POST provider:/v1/uploads", () => problem(403, "expired"));
    expectPublished(await run(prepared(draftWith([first]))));
    expect(world.sent("POST /media/grants")).toHaveLength(2);

    const late = harness([first]);
    late.world.lose("POST provider:/v1/uploads");
    late.world.lose("HEAD provider:");
    await late.run(prepared(draftWith([first])));
    const stopped = late.saved.at(-1) ?? prepared();
    const upload = stopped.uploads[crypto.contentIdText(first)];
    if (upload?.step !== "granted") throw new Error("expected a grant");
    // The grant expired by the device clock: a new grant, no upload under the old one.
    late.world.objects.clear();
    const expired = {
      ...stopped,
      uploads: { [crypto.contentIdText(first)]: { ...upload, expiresAt: now - 1 } },
    };
    expectPublished(await late.run(expired));
    expect(late.world.sent("POST /media/grants")).toHaveLength(2);
    expect(late.world.sent("POST provider:/v1/uploads")).toHaveLength(2);
  });

  test("a device clock ahead of the hub's by more than a grant's life stops after one grant", async () => {
    // The hub clock is 1000 seconds behind the device's: every grant it
    // gives has expired by the device clock.
    const { world, run } = harness([first], now - 1000);
    expect(await run(prepared(draftWith([first])))).toMatchObject({
      kind: "refused",
      refusal: { code: "device_clock", objects: [crypto.contentIdText(first)] },
    });
    expect(world.sent("POST /media/grants")).toHaveLength(1);
    expect(world.sent("POST provider:")).toHaveLength(0);
  });

  test("a grant refused again under a new grant stops the run", async () => {
    const { world, run } = harness([first]);
    world.once("POST provider:/v1/uploads", () => problem(403, "grant_refused"));
    world.once("POST provider:/v1/uploads", () => problem(403, "grant_refused"));
    expect(await run(prepared(draftWith([first])))).toMatchObject({
      kind: "refused",
      refusal: { code: "unexpected", objects: [crypto.contentIdText(first)] },
    });
    expect(world.sent("POST /media/grants")).toHaveLength(2);
  });

  test("rate_limited waits at most until the grant expires", async () => {
    const { world, run } = harness([first]);
    world.once("POST provider:/v1/uploads", () =>
      problem(429, "rate_limited", {}, { "Retry-After": "86400" }),
    );
    expect(await run(prepared(draftWith([first])))).toMatchObject({
      kind: "retry",
      reason: "rate_limited",
      after: 300,
    });
    const pending = prepared(draftWith([first]));
    const shortGrant = harness([first]);
    shortGrant.world.now = now - 900 + 30;
    shortGrant.world.once("POST provider:/v1/uploads", () =>
      problem(429, "rate_limited", {}, { "Retry-After": "90" }),
    );
    expect(await shortGrant.run(pending)).toMatchObject({
      kind: "retry",
      reason: "rate_limited",
      after: 30,
    });
  });

  test("unavailable and provider failures wait", async () => {
    const { world, run } = harness([first]);
    world.once("POST provider:/v1/uploads", () =>
      problem(503, "unavailable", {}, { "Retry-After": "3" }),
    );
    expect(await run(prepared(draftWith([first])))).toMatchObject({
      kind: "retry",
      reason: "unavailable",
      after: 3,
    });
    world.once("POST provider:/v1/uploads", () => problem(500, "provider_failure"));
    expect(await run(prepared(draftWith([first])))).toMatchObject({
      kind: "retry",
      reason: "unavailable",
    });
  });

  // Binding section 5.4, row by row: what each refusal of an upload gives.
  test.each([
    [409, "reservation_lost", { kind: "retry", reason: "unavailable" }],
    [408, "request_timeout", { kind: "retry", reason: "unavailable" }],
    [500, "provider_failure", { kind: "retry", reason: "unavailable" }],
    [422, "size_mismatch", { kind: "retry", reason: "unexpected" }],
    [422, "hash_mismatch", { kind: "retry", reason: "unexpected" }],
    [403, "delisted", { kind: "refused", refusal: { code: "delisted" } }],
    [403, "account_not_served", { kind: "refused", refusal: { code: "account_not_served" } }],
    [413, "too_large", { kind: "refused", refusal: { code: "too_large" } }],
    [400, "unknown_media_type", { kind: "refused", refusal: { code: "unknown_media_type" } }],
  ])("an upload refused with %i %s", async (status, code, expected) => {
    const { world, run } = harness([first]);
    world.once("POST provider:/v1/uploads", () => problem(status, code));
    const result = await run(prepared(draftWith([first])));
    expect(result).toMatchObject(expected);
    if (result.kind === "refused") {
      expect(result.refusal.objects).toEqual([crypto.contentIdText(first)]);
    }
    expect(world.sent("POST /media/grants")).toHaveLength(1);
  });

  test.each([
    [400, "malformed"],
    [400, "over_limit"],
    [400, "unknown_version"],
    [400, "unknown_critical_extension"],
    [400, "unsupported_algorithm"],
    [400, "wrong_structure_type"],
    [403, "wrong_provider"],
    [403, "wrong_signer"],
    [403, "bad_signature"],
    [403, "not_yet_valid"],
    [403, "expired"],
  ])("an upload whose grant is refused with %i %s asks for a new grant", async (status, code) => {
    const { world, run } = harness([first]);
    world.once("POST provider:/v1/uploads", () => problem(status, code));
    expectPublished(await run(prepared(draftWith([first]))));
    expect(world.sent("POST /media/grants")).toHaveLength(2);
  });

  test("bytes changed on the way three times stop the upload with bytes_altered", async () => {
    const { world, drafts, again } = harness([first]);
    drafts.put(prepared(draftWith([first])));
    const id = crypto.contentIdText(first);
    for (const code of ["size_mismatch", "hash_mismatch"]) {
      world.once("POST provider:/v1/uploads", () => problem(422, code));
      expect(await again()).toMatchObject({ kind: "retry", reason: "unexpected" });
    }
    world.once("POST provider:/v1/uploads", () => problem(422, "size_mismatch"));
    expect(await again()).toMatchObject({
      kind: "refused",
      refusal: { code: "bytes_altered", objects: [id] },
    });
    // The count survives runs and the grant's replacement: one grant here.
    expect(world.sent("POST provider:/v1/uploads")).toHaveLength(3);
    expect(drafts.current().uploads[id]).toMatchObject({ step: "granted", altered: 2 });
  });

  test("the count of changed bytes goes on under a new grant", async () => {
    const { world, drafts, again } = harness([first]);
    drafts.put(prepared(draftWith([first])));
    world.once("POST provider:/v1/uploads", () => problem(422, "hash_mismatch"));
    expect(await again()).toMatchObject({ kind: "retry", reason: "unexpected" });
    world.once("POST provider:/v1/uploads", () => problem(422, "hash_mismatch"));
    expect(await again()).toMatchObject({ kind: "retry", reason: "unexpected" });
    // The grant is refused, and the next one meets the third change.
    world.once("POST provider:/v1/uploads", () => problem(403, "expired"));
    world.once("POST provider:/v1/uploads", () => problem(422, "hash_mismatch"));
    expect(await again()).toMatchObject({ kind: "refused", refusal: { code: "bytes_altered" } });
    expect(world.sent("POST /media/grants")).toHaveLength(2);
  });

  test.each([
    [429, "rate_limited", "rate_limited"],
    [503, "unavailable", "unavailable"],
  ])("a HEAD answered %i waits as Retry-After says", async (status, code, reason) => {
    const { world, again, drafts } = harness([first]);
    drafts.put(prepared(draftWith([first])));
    // The upload's answer is lost, and the provider asks to wait when asked.
    world.once("POST provider:/v1/uploads", () => {
      throw new TypeError("the connection broke");
    });
    world.once("HEAD provider:/v1/objects/", () =>
      problem(status, code, {}, { "Retry-After": "7" }),
    );
    expect(await again()).toMatchObject({ kind: "retry", reason, after: 7 });
    // The next run asks first, before it sends the bytes again.
    world.once("HEAD provider:/v1/objects/", () =>
      problem(status, code, {}, { "Retry-After": "11" }),
    );
    expect(await again()).toMatchObject({ kind: "retry", reason, after: 11 });
    expect(world.sent("POST provider:/v1/uploads")).toHaveLength(1);
  });

  // Each answer to the upload, and to the HEAD that asks for the object.
  const broken = () => Promise.reject(new TypeError("the connection broke"));
  const absent = () => problem(404, "not_found");
  const bare = (status: number) => () => new Response(null, { status });
  const waits = () => new Response(null, { status: 503, headers: { "Retry-After": "5" } });
  test.each([
    ["no answer", broken, broken, "node_off"],
    ["an upload that breaks off", broken, absent, "node_slow"],
    ["its proxy's 502", bare(502), bare(502), "node_off"],
    ["its proxy's 503", bare(503), bare(503), "node_off"],
    ["rate_limited", () => problem(429, "rate_limited"), absent, "node_full"],
    ["unavailable", () => problem(503, "unavailable"), waits, "node_slow"],
    ["provider_failure", () => problem(500, "provider_failure"), bare(500), "node_slow"],
  ])("the person's own node gets one name for %s", async (_, upload, head, reason) => {
    const { world, run, again } = harness([first]);
    world.ownNode = true;
    for (let request = 0; request < 3; request += 1) {
      world.once("POST provider:/v1/uploads", upload);
      world.once("HEAD provider:/v1/objects/", head);
    }
    expect(await run(prepared(draftWith([first])))).toMatchObject({ kind: "retry", reason });
    // The next run asks for the object first, and says the same.
    expect(await again()).toMatchObject({ kind: "retry", reason });
  });

  test("the person's own node that does not serve the account is named", async () => {
    const { world, run } = harness([first]);
    world.ownNode = true;
    world.once("POST provider:/v1/uploads", () => problem(403, "account_not_served"));
    expect(await run(prepared(draftWith([first])))).toMatchObject({
      kind: "refused",
      refusal: { code: "node_refused", objects: [crypto.contentIdText(first)] },
    });
  });

  test("a delisted object needs the person", async () => {
    const { world, run } = harness([first]);
    world.once("POST provider:/v1/uploads", () => problem(403, "delisted"));
    expect(await run(prepared(draftWith([first])))).toMatchObject({
      kind: "refused",
      refusal: { code: "delisted", objects: [crypto.contentIdText(first)] },
    });
  });

  test.each([
    ["of another size", () => second],
    ["of the same size", () => picture(9)],
  ])("bytes other than the draft's, %s, are never uploaded", async (_, given) => {
    const world = new World(now);
    const client = createApiClient({
      baseUrl: hubUrl,
      fetch: world.fetch,
      signer: session.signer(clock),
    });
    const result = await publishPost({
      crypto,
      session,
      client,
      fetch: world.fetch,
      clock,
      pending: prepared(draftWith([first])),
      bytes: async () => given(),
      save: async () => true,
    });
    expect(result).toMatchObject({
      kind: "refused",
      refusal: { code: "bytes_changed", objects: [crypto.contentIdText(first)] },
    });
    expect(world.sent("POST provider:")).toHaveLength(0);
  });
});

describe("the hub's registration answers", () => {
  test("objects_missing uploads those again under new grants, with the same manifest", async () => {
    const { world, run } = harness();
    const missing = crypto.contentIdText(second);
    world.once("PUT /media/manifests/", () => {
      world.objects.delete(missing);
      return problem(409, "objects_missing", { objects: [missing] });
    });
    expectPublished(await run(prepared()));
    expect(world.sent("POST /media/grants")).toHaveLength(3);
    expect(world.sent("POST provider:/v1/uploads")).toHaveLength(3);
    expectConverged(world);
  });

  test("files that a provider holds already are registered there, and uploaded only if they are gone", async () => {
    const heldAt = "7".repeat(64);
    const draft = { ...draftWith([first, second]), heldAt };
    const kept = harness();
    const result = expectPublished(await kept.run(prepared(draft)));
    expect(result.pending.provider?.id).toBe(heldAt);
    expect(kept.world.sent("POST ")).toEqual([]);

    const gone = harness();
    gone.world.once("PUT /media/manifests/", () =>
      problem(409, "objects_missing", {
        objects: [first, second].map((bytes) => crypto.contentIdText(bytes)),
      }),
    );
    // The grants name another provider, so a new manifest does too.
    const again = expectPublished(await gone.run(prepared(draft)));
    expect(again.pending.provider?.id).not.toBe(heldAt);
    expect(gone.world.sent("POST provider:/v1/uploads")).toHaveLength(2);
    expect(gone.world.manifests.size).toBe(1);
  });

  test("unsupported_location uploads all of them again, for a new manifest", async () => {
    const { world, run } = harness();
    world.once("PUT /media/manifests/", () => {
      world.objects.clear();
      return problem(422, "unsupported_location");
    });
    const result = expectPublished(await run(prepared()));
    expect(world.sent("POST provider:/v1/uploads")).toHaveLength(4);
    expect(world.objects.size).toBe(2);
    expect(result.pending.retired).toEqual([]);
    const sent = world.sent("PUT /media/manifests/").map((request) => request.url);
    expect(new Set(sent).size).toBe(2);
  });

  test("scan_pending waits as long as the hub says", async () => {
    const { world, run, again } = harness();
    world.once("PUT /media/manifests/", () =>
      problem(409, "scan_pending", {}, { "Retry-After": "10" }),
    );
    expect(await run(prepared())).toMatchObject({ kind: "retry", after: 10 });
    expectPublished(await again());
    expectConverged(world);
  });

  test("a scan refusal names the image to replace", async () => {
    const { world, run } = harness();
    const refused = crypto.contentIdText(first);
    world.once("PUT /media/manifests/", () =>
      problem(422, "image_location_metadata", { objects: [refused] }),
    );
    const result = await run(prepared());
    expect(result).toMatchObject({
      kind: "refused",
      refusal: { code: "image_location_metadata", objects: [refused], block: null },
    });
  });

  test("replacing a refused image drops the manifest the hub refused", async () => {
    const { world, saved, run } = harness([first, second, picture(3)]);
    world.once("PUT /media/manifests/", () =>
      problem(422, "image_location_metadata", { objects: [crypto.contentIdText(first)] }),
    );
    await run(prepared());
    const stopped = saved.at(-1);
    if (stopped === undefined) throw new Error("nothing saved");
    const revised = revisePost(crypto, stopped, draftWith([picture(3), second]));
    if (!revised.ok) throw new Error("the revision is refused");
    // The hub answered, so it holds no copy and will get none.
    expect(revised.pending.retired).toEqual([]);
    expect(revised.pending.uploads[crypto.contentIdText(second)]).toEqual({ step: "held" });
    expectPublished(await run(revised.pending));
    expect(world.sent(`PUT /media/manifests/${stopped.manifest?.id}`)).toHaveLength(1);
    expect(world.sent("DELETE /media/manifests/")).toHaveLength(0);
    expect(world.manifests.size).toBe(1);
    // The kept image was not uploaded again.
    expect(world.sent("POST provider:/v1/uploads")).toHaveLength(3);
  });

  test("replacing an image while the registration is in flight registers and deletes the manifest given up", async () => {
    const { world, drafts, run, again } = harness([first, second, picture(3)]);
    let second_: PublishResult | undefined;
    let given: string | undefined;
    world.once("PUT /media/manifests/", async (request) => {
      // The person replaces an image while the registration is on its way,
      // and the composer runs the new value at once.
      const current = drafts.current();
      given = current.manifest?.id;
      const revised = revisePost(crypto, current, draftWith([picture(3), second]));
      if (!revised.ok || !(await drafts.save(revised.pending))) throw new Error("not revised");
      second_ = await again();
      // Then the first registration arrives.
      return world.answer(request);
    });
    expect(await run(prepared())).toEqual({ kind: "superseded" });
    expectPublished(second_ ?? { kind: "superseded" });
    // The late copy found the manifest deleted: the hub keeps only the new one.
    expect(world.deleted).toEqual([given]);
    expect(world.manifests.size).toBe(1);
    expect(world.manifests.has(given ?? "")).toBe(false);
  });

  test("rate_limited, unavailable and the other refusals", async () => {
    const { world, run } = harness();
    world.once("PUT /media/manifests/", () =>
      problem(429, "rate_limited", {}, { "Retry-After": "4" }),
    );
    expect(await run(prepared())).toMatchObject({
      kind: "retry",
      reason: "rate_limited",
      after: 4,
    });
    world.once("PUT /media/manifests/", () => problem(409, "storage_full"));
    expect(await run(prepared())).toMatchObject({
      kind: "refused",
      refusal: { code: "storage_full" },
    });
    world.once("PUT /media/manifests/", () =>
      problem(422, "media_type_not_supported", { objects: ["ab"] }),
    );
    expect(await run(prepared())).toMatchObject({
      kind: "refused",
      refusal: { code: "media_type_not_supported", objects: ["ab"] },
    });
  });
});

describe("the hub's post answers", () => {
  test("manifest_mismatch registers the manifest again", async () => {
    const { world, run } = harness();
    world.once("PUT /posts/", () => problem(409, "manifest_mismatch"));
    expectPublished(await run(prepared()));
    expect(world.sent("PUT /media/manifests/")).toHaveLength(2);
    expectConverged(world);
  });

  test("a refusal of the first copy clears the signed post, so the draft can change", async () => {
    const { world, drafts, run } = harness();
    world.once("PUT /posts/", () => problem(422, "too_long", { block: 0 }));
    expect(await run(prepared())).toMatchObject({
      kind: "refused",
      refusal: { code: "too_long", block: 0 },
    });
    expect(drafts.current().post).toBeNull();
  });

  test("a refusal after a lost answer keeps the post the hub took", async () => {
    const { world, drafts, run, again } = harness();
    world.lose("PUT /posts/");
    await run(prepared());
    // The device was signed out before the next run.
    world.once("PUT /posts/", () => problem(403, "wrong_signer"));
    expect(await again()).toMatchObject({
      kind: "refused",
      refusal: { code: "device_not_accepted" },
    });
    expect(drafts.current().post).not.toBeNull();
    expect(revisePost(crypto, drafts.current(), draftWith([first, second], "Other."))).toEqual({
      ok: false,
      fault: { code: "post_signed" },
    });
    expect(world.posts.size).toBe(1);
  });

  // The status the posts module gives each code (its README, "Refusals").
  const statuses: Record<string, number> = {
    wrong_signer: 403,
    bad_signature: 403,
    wrong_account: 403,
    page_not_public: 409,
    too_many_highlights: 409,
    page_not_found: 404,
    manifest_mismatch: 409,
    draft_not_approved: 409,
    media_not_scanned: 409,
    post_deleted: 409,
    post_not_found: 404,
    topic_removed: 409,
    account_deleted: 410,
    malformed: 400,
    over_limit: 400,
    unknown_version: 400,
    unknown_critical_extension: 400,
    unsupported_algorithm: 400,
    wrong_structure_type: 400,
    post_id_mismatch: 400,
    invalid_cursor: 400,
    invalid_limit: 400,
  };

  /** A text post whose first copy got no answer, then a later copy answered with `answer`. */
  async function laterCopy(answer: () => Response) {
    const { world, drafts, run, again } = harness([]);
    world.once("PUT /posts/", () => {
      throw new TypeError("the connection broke");
    });
    await run(prepared(draftWith([], "Words.")));
    const signed = drafts.current().post;
    world.once("PUT /posts/", answer);
    const result = await again();
    return { result, signed, kept: drafts.current().post };
  }

  // What a refusal of a later copy proves, code by code, by the order of
  // the hub's checks (README, "The state machine"). Written out here, so a
  // changed row of `postAnswers` fails.
  const laterCopies: readonly (readonly [string, "not_published" | "published" | "unknown"])[] = [
    ["malformed", "not_published"],
    ["over_limit", "not_published"],
    ["unknown_version", "not_published"],
    ["unknown_critical_extension", "not_published"],
    ["unsupported_algorithm", "not_published"],
    ["wrong_structure_type", "not_published"],
    ["post_id_mismatch", "not_published"],
    ["bad_signature", "not_published"],
    ["expiring_manifest", "not_published"],
    ["unknown_source", "not_published"],
    ["media_mismatch", "not_published"],
    ["not_yet_valid", "not_published"],
    ["unsupported_block", "not_published"],
    ["invalid_characters", "not_published"],
    ["not_normalized", "not_published"],
    ["invalid_format", "not_published"],
    ["cluster_too_long", "not_published"],
    ["too_long", "not_published"],
    ["unused_media", "not_published"],
    ["aspect_mismatch", "not_published"],
    ["media_not_scanned", "not_published"],
    ["media_refused", "not_published"],
    ["duration_mismatch", "not_published"],
    ["unsupported_ratio", "not_published"],
    ["poster_missing", "not_published"],
    ["post_deleted", "published"],
    ["wrong_signer", "unknown"],
    ["wrong_account", "unknown"],
    ["page_not_public", "unknown"],
    ["too_many_highlights", "not_published"],
    ["page_not_found", "unknown"],
    ["manifest_mismatch", "unknown"],
    ["draft_not_approved", "unknown"],
    ["expired", "unknown"],
    ["post_not_found", "unknown"],
    ["topic_removed", "unknown"],
    ["invalid_cursor", "unknown"],
    ["invalid_limit", "unknown"],
    ["account_deleted", "unknown"],
  ];

  test("the list of later copies names every code of the posts module once", () => {
    expect(laterCopies.map(([code]) => code).sort()).toEqual([...postProblemCodes].sort());
  });

  test.each(laterCopies)(
    "a later copy refused with %s leaves the post %s",
    async (code, standing) => {
      const { result, signed, kept } = await laterCopy(() => problem(statuses[code] ?? 422, code));
      expect(result.kind).toBe("refused");
      expect(kept).toEqual(standing === "not_published" ? null : signed);
    },
  );

  test.each([
    ["a refused request signature", 401, "bad_signature", "refused", true],
    ["a body over the limit", 413, "over_limit", "refused", false],
    ["a wait", 429, "rate_limited", "retry", true],
    ["a server failure", 500, "internal", "retry", true],
    ["a code this client does not know", 409, "newer_code", "refused", true],
  ])("a later copy answered with %s: %s, post kept %s", async (_, status, code, kind, keep) => {
    const { result, signed, kept } = await laterCopy(() => problem(status, code));
    expect(result.kind).toBe(kind);
    expect(kept).toEqual(keep ? signed : null);
  });

  test("a later copy refused by the body limit, a 413 with no code, clears the post", async () => {
    // The hub's body limit answers before the handler, with a problem that
    // carries only the status: it reads nothing but the size.
    const { result, kept } = await laterCopy(
      () =>
        new Response(
          JSON.stringify({ type: "about:blank", title: "Payload Too Large", status: 413 }),
          {
            status: 413,
            headers: { "Content-Type": "application/problem+json" },
          },
        ),
    );
    expect(result.kind).toBe("refused");
    expect(kept).toBeNull();
  });

  test.each(laterCopies.map(([code]) => code))(
    "a refusal of the first copy with %s",
    async (code) => {
      const { world, drafts, run } = harness([]);
      world.once("PUT /posts/", () => problem(statuses[code] ?? 422, code));
      expect((await run(prepared(draftWith([], "Words.")))).kind).toBe("refused");
      // No other copy went out, so the hub holds none; post_deleted says it once did.
      expect(drafts.current().post === null).toBe(code !== "post_deleted");
    },
  );

  test("a lost post answer keeps the post, and the draft cannot change until it settles", async () => {
    const { world, saved, run } = harness();
    world.lose("PUT /posts/");
    await run(prepared());
    const stopped = saved.at(-1) ?? prepared();
    expect(stopped.post).not.toBeNull();
    expect(revisePost(crypto, stopped, draftWith([first, second], "Other words."))).toEqual({
      ok: false,
      fault: { code: "post_signed" },
    });
  });
});

test("the hub is told that a post is a highlight, and nothing of an ordinary one", async () => {
  for (const highlight of [true, false]) {
    const { world, run } = harness();
    expectPublished(await run(prepared({ ...draftWith([]), highlight })));
    const [sent] = world.sent("PUT /posts/");
    const body = JSON.parse(new TextDecoder().decode(sent?.body ?? new Uint8Array()));
    expect(body.highlight).toBe(highlight ? true : undefined);
  }
});

describe("a post by an organisation", () => {
  const organisation = "0e".repeat(16);
  const north = (images: readonly Uint8Array[], text?: string) => ({
    ...draftWith(images, text),
    organisation,
  });
  /** A device to which the hub shares another voice key at each question. */
  const speaking = () => {
    const keyIds: string[] = [];
    const voice = async () => {
      const key = crypto.generateVoiceKey(fromHex(organisation));
      keyIds.push(toHex(key.keyId));
      return { session: key.session(session), createdAt: unixSeconds(now - 3600) };
    };
    return { keyIds, voice };
  };
  const hexOf = (envelope = "") => toHex(fromBase64(envelope));

  test("its key signs the manifest and the post, and its account takes the uploads", async () => {
    const { keyIds, voice } = speaking();
    const { world, run } = harness(undefined, undefined, undefined, voice);
    const { pending } = expectPublished(await run(prepared(north([first, second]))));
    expect(keyIds).toHaveLength(1);
    const signed = [hexOf(pending.manifest?.envelope), hexOf(pending.post?.envelope)];
    for (const envelope of signed) {
      expect(envelope).toContain(keyIds[0]);
      expect(envelope).toContain(organisation);
      expect(envelope).toContain((now - 3600).toString(16).padStart(16, "0"));
    }
    const media = world.requests.filter(({ url }) => url.startsWith("/media/"));
    expect(media).toHaveLength(3);
    for (const { url } of media) expect(url).toContain(`?organisation=${organisation}`);
  });

  test.each([["PUT /media/manifests/"], ["PUT /posts/"]])(
    "after a key that ended, %s goes again with the one that took its place",
    async (step) => {
      const { keyIds, voice } = speaking();
      const { world, run } = harness(undefined, undefined, undefined, voice);
      world.once(step, () => problem(403, "wrong_signer"));
      const { pending } = expectPublished(await run(prepared(north([first, second]))));
      expect(keyIds).toHaveLength(2);
      for (const signed of [pending.manifest, pending.post]) {
        expect(hexOf(signed?.envelope)).toContain(keyIds[1]);
      }
      expect(world.manifests.size).toBe(1);
      expect(world.sent("POST provider:/v1/uploads")).toHaveLength(2);
    },
  );

  test("a key that the hub refuses twice, or that the device lacks, stops it with nothing signed", async () => {
    const twice = harness([], undefined, undefined, speaking().voice);
    for (let i = 0; i < 2; i += 1) {
      twice.world.once("PUT /posts/", () => problem(403, "wrong_signer"));
    }
    const none = harness([], undefined, undefined, async () => null);
    for (const { run } of [twice, none]) {
      expect(await run(prepared(north([], "Words.")))).toMatchObject({
        kind: "refused",
        refusal: { code: "voice_key_ended" },
        pending: { post: null },
      });
    }
  });

  test("one that the hub may hold is not signed again", async () => {
    const { voice } = speaking();
    const { world, run, again } = harness([], undefined, undefined, voice);
    world.lose("PUT /posts/");
    const lost = await run(prepared(north([], "Words.")));
    world.once("PUT /posts/", () => problem(403, "wrong_signer"));
    expect(await again()).toMatchObject({
      kind: "refused",
      refusal: { code: "voice_key_ended" },
      pending: { post: { id: "pending" in lost ? lost.pending.post?.id : null } },
    });
    expect(world.sent("PUT /posts/")).toHaveLength(2);
  });

  test("whoever may no longer act for it is told so, and has nothing to give up", async () => {
    const { voice } = speaking();
    const { world, run, abandon } = harness(undefined, undefined, undefined, voice);
    world.once("PUT /posts/", () => problem(403, "wrong_account"));
    const refusal = { code: "wrong_account" };
    expect(await run(prepared(north([first, second])))).toMatchObject({ refusal });
    const left = () => problem(404, "organisation_not_found");
    world.once("DELETE /media/manifests/", left);
    expect(await abandon()).toEqual({ kind: "abandoned" });
    world.once("POST /media/grants", left);
    expect(await run(prepared(north([first])))).toMatchObject({ refusal });
    // Its registration may still arrive, so an abandon first sends it again.
    const late = harness(undefined, undefined, undefined, voice);
    late.world.lose("PUT /media/manifests/");
    await late.run(prepared(north([first, second])));
    late.world.once("PUT /media/manifests/", left);
    expect(await late.abandon()).toEqual({ kind: "abandoned" });
  });

  test("abandoning finds one that only its members read", async () => {
    const { world, drafts, run, abandon } = harness([], undefined, undefined, speaking().voice);
    world.lose("PUT /posts/");
    await run(prepared(north([], "Words.")));
    world.once("GET /posts/", () => problem(404, "post_not_found"));
    const postId = drafts.current().post?.id;
    expect(await abandon()).toEqual({ kind: "published", postId });
    for (const { url } of world.sent("GET /posts/own")) {
      expect(url).toContain(`organisation=${organisation}`);
    }
  });

  test("a change of the author uploads for the new one and gives up what the other had", async () => {
    const { voice } = speaking();
    const { world, drafts, run } = harness(undefined, undefined, undefined, voice);
    world.once("PUT /posts/", () => problem(422, "invalid_format", { block: 0 }));
    await run(prepared(north([first, second])));
    const revised = revisePost(crypto, drafts.current(), draftWith([first, second]));
    if (!revised.ok) throw new Error(revised.fault.code);
    const before = world.requests.length;
    expect(await drafts.save(revised.pending)).toBe(true);
    expectPublished(await run(revised.pending));
    const media = world.requests.slice(before).filter(({ url }) => url.startsWith("/media/"));
    expect(media.map(({ method, url }) => [method, url.includes("?organisation=")])).toEqual([
      ["DELETE", true],
      ["POST", false],
      ["POST", false],
      ["PUT", false],
    ]);
  });
});

test("an abort stops the upload and leaves a value the next run finishes", async () => {
  const { world, saved, run } = harness([first]);
  const controller = new AbortController();
  world.once("POST provider:/v1/uploads", () => {
    controller.abort();
    throw new DOMException("aborted", "AbortError");
  });
  expect(await run(prepared(draftWith([first])), controller.signal)).toMatchObject({
    kind: "aborted",
  });
  const stopped = saved.at(-1);
  expect(stopped?.uploads[crypto.contentIdText(first)]).toMatchObject({
    step: "granted",
    sent: true,
  });
  expectPublished(await run(stopped ?? prepared()));
  expect(world.sent("POST /media/grants")).toHaveLength(1);
});

test("text, alt text, language and label change without a new manifest", async () => {
  const { world, saved, run } = harness();
  world.once("PUT /posts/", () => problem(422, "invalid_format", { block: 0 }));
  await run(prepared());
  const stopped = saved.at(-1) ?? prepared();
  const revised = revisePost(crypto, stopped, {
    ...draftWith([first, second], "Better words."),
    paidPartnership: true,
  });
  if (!revised.ok) throw new Error("refused");
  expect(revised.pending.manifest).toEqual(stopped.manifest);
  expectPublished(await run(revised.pending));
  expect(world.manifests.size).toBe(1);
  expect(world.posts.size).toBe(1);
  // The label is the byte after the envelope's header, the version, the
  // account, the created at and the language "en" (posts protocol section 7).
  const labels = saved.flatMap(({ post }) =>
    post === null ? [] : [fromBase64(post.envelope)[42 + 1 + 16 + 8 + 1 + 2]],
  );
  expect([labels[0], labels.at(-1)]).toEqual([0, 1]);
});

test("a draft fault comes back before anything is sent", () => {
  const bad = draftWith([first]);
  const image = bad.blocks[1];
  if (image?.kind !== "image") throw new Error("no image");
  const result = preparePost(crypto, {
    ...bad,
    blocks: [bad.blocks[0] ?? image, { kind: "image", image: { ...image.image, width: 801 } }],
  });
  expect(result).toEqual({ ok: false, fault: { code: "aspect_mismatch", block: 1 } });
});

describe("a draft of a part", () => {
  const request = "0c".repeat(16);
  const part = { request, number: 2, part: 1 };
  const organisation = "0e".repeat(16);

  test("goes to the other side for the one that delivers it, and nothing is published", async () => {
    const voice = async () => {
      const key = crypto.generateVoiceKey(fromHex(organisation));
      return { session: key.session(session), createdAt: unixSeconds(now) };
    };
    const { world, run } = harness(undefined, undefined, undefined, voice);
    const pending = prepared({ ...draftWith([first, second]), organisation, part });
    const result = await run(pending);
    if (result.kind !== "submitted") throw new Error(`not submitted: ${result.kind}`);
    expect(world.drafts).toEqual([
      {
        url: `/collaborations/requests/${request}/drafts?organisation=${organisation}`,
        body: { number: 2, part: 1, post: result.pending.post?.envelope },
      },
    ]);
    expect(result.postId).toBe(result.pending.post?.id);
    expect(world.posts.size).toBe(0);
  });

  test("opens again after any refusal, also of a second copy, and moves to a newer version", async () => {
    const { world, drafts, run, again } = harness([]);
    const words = draftWith([], "Only words.");
    world.lose("POST /collaborations/");
    const lost = await run(prepared({ ...words, part }));
    expect(lost).toMatchObject({ kind: "retry", reason: "network" });
    world.once("POST /collaborations/", () => problem(409, "terms_changed"));
    expect(await again()).toMatchObject({ kind: "refused", refusal: { code: "terms_changed" } });
    const next = revisePost(crypto, drafts.current(), { ...words, part: { ...part, number: 3 } });
    if (!next.ok) throw new Error(`the draft is refused: ${next.fault.code}`);
    expect(await run(next.pending)).toMatchObject({ kind: "submitted" });
    expect(world.drafts.at(-1)?.body).toMatchObject({ number: 3 });
  });

  test("is given up without a question about a post, unless the hub keeps its photos for it", async () => {
    const { world, run, abandon } = harness();
    world.lose("POST /collaborations/");
    await run(prepared({ ...draftWith([first, second]), part }));
    expect(await abandon()).toMatchObject({ kind: "published" });
    expect(world.manifests.size).toBe(1);
    expect(world.sent("GET /posts/")).toEqual([]);
  });
});

describe("abandoning", () => {
  test("deletes the manifest and every manifest given up", async () => {
    const { world, drafts, run, abandon } = harness();
    world.once("PUT /posts/", () => problem(422, "invalid_format", { block: 0 }));
    await run(prepared());
    const stopped = drafts.current();
    expect(stopped.post).toBeNull();
    expect(await abandon()).toEqual({ kind: "abandoned" });
    expect(world.manifests.size).toBe(0);
    // Again, after a lost answer: the manifest is gone, which is the same.
    expect(await abandon(stopped)).toEqual({ kind: "abandoned" });
    // An abandoned value never publishes, and cannot be revised.
    expect(await run(drafts.current())).toEqual({ kind: "abandoned" });
    expect(revisePost(crypto, drafts.current(), draftWith([first, second]))).toEqual({
      ok: false,
      fault: { code: "abandoned" },
    });
    expect(world.posts.size).toBe(0);
  });

  test("a post with images whose answer was lost is published, and its manifest stays", async () => {
    const { world, drafts, run, abandon } = harness();
    world.lose("PUT /posts/");
    await run(prepared());
    const stopped = drafts.current();
    expect(await abandon()).toEqual({ kind: "published", postId: stopped.post?.id });
    expect(world.manifests.size).toBe(1);
  });

  test("a text post whose answer was lost is published, and abandoning says so", async () => {
    const { world, drafts, run, abandon } = harness([]);
    world.lose("PUT /posts/");
    expect(await run(prepared(draftWith([], "Only words.")))).toMatchObject({
      kind: "retry",
      reason: "network",
    });
    const postId = drafts.current().post?.id;
    expect(await abandon()).toEqual({ kind: "published", postId });
    expect(world.posts.size).toBe(1);
    // The question is the public read: it carries no signature.
    const [read] = world.sent("GET /posts/");
    expect(new Headers(read?.init.headers).has("whitespace-signature")).toBe(false);
  });

  test("a post for members alone names its pages, whose comments it takes and its topic, and abandoning finds it in the own list", async () => {
    const { world, drafts, run, abandon } = harness([]);
    const pages = { organisation: null, project: "b1".repeat(16), on_timeline: false };
    const words = draftWith([], "Only words.");
    const revised = revisePost(crypto, prepared(words), {
      ...words,
      pages,
      comments: "followers",
      topic: "music",
    });
    if (!revised.ok) throw new Error(revised.fault.code);
    world.lose("PUT /posts/");
    expect(await run(revised.pending)).toMatchObject({ kind: "retry" });
    const postId = drafts.current().post?.id ?? "";
    expect(world.pages.get(postId)).toEqual(pages);
    expect(world.limits.get(postId)).toBe("followers");
    expect(world.topics.get(postId)).toBe("music");
    expect(await abandon()).toEqual({ kind: "published", postId });
  });

  test("a text post sent without an answer is abandoned only once the hub's clock shows no copy can arrive", async () => {
    const { world, drafts, run, abandon, advance } = harness([]);
    world.once("PUT /posts/", () => {
      throw new TypeError("offline");
    });
    await run(prepared(draftWith([], "Only words.")));
    // A copy commits by 10 + 300 + 1 + 30 seconds after it was sent, and
    // the hub's read may have looked 30 seconds before its answer's Date.
    expect(POST_SETTLED_SECS).toBe(371);
    expect(await abandon()).toEqual({
      kind: "in_flight",
      pending: drafts.current(),
      after: POST_SETTLED_SECS,
    });
    // The device clock decides nothing, far ahead or far behind.
    advance(100_000);
    expect(await abandon()).toMatchObject({ kind: "in_flight", after: POST_SETTLED_SECS });
    advance(-200_000);
    expect(await abandon()).toMatchObject({ kind: "in_flight", after: POST_SETTLED_SECS });
    world.now += POST_SETTLED_SECS - 1;
    expect(await abandon()).toMatchObject({ kind: "in_flight", after: 1 });
    world.now += 1;
    expect(await abandon()).toEqual({ kind: "abandoned" });
    // Each call asked the hub again.
    expect(world.sent("GET /posts/")).toHaveLength(5);
  });

  test("a 404 for a text post without a Date the client can read is not final", async () => {
    const { world, drafts, run, abandon } = harness([]);
    world.once("PUT /posts/", () => {
      throw new TypeError("offline");
    });
    await run(prepared(draftWith([], "Only words.")));
    world.now += POST_SETTLED_SECS;
    for (const date of [null, "yesterday", "1797590000", "Thu, 17 Dec 2026 10:00:00 +0000"]) {
      world.once("GET /posts/", () =>
        problem(404, "post_not_found", {}, date === null ? {} : { Date: date }),
      );
      const result = await abandon();
      expect(result).toMatchObject({ kind: "retry", pending: drafts.current() });
      expect(result.kind === "retry" && result.error?.kind === "problem").toBe(true);
    }
    expect(await abandon()).toEqual({ kind: "abandoned" });
  });

  test("a text post that arrives after an abandon began is published, not abandoned", async () => {
    const { world, run, abandon } = harness([]);
    let during: Abandoned | undefined;
    world.once("PUT /posts/", async (request) => {
      // The abandon runs while the post is on its way, and the hub takes
      // the post afterwards.
      during = await abandon();
      return world.answer(request);
    });
    expectPublished(await run(prepared(draftWith([], "Only words."))));
    expect(during).toMatchObject({ kind: "in_flight", after: POST_SETTLED_SECS });
    expect(await abandon()).toMatchObject({ kind: "published" });
    expect(world.posts.size).toBe(1);
  });

  test("a text post never sent, or answered, does not make the abandon wait", async () => {
    // Answered: the first copy was lost, the second refused with a wait
    // long after, so only the first may still arrive, and it no longer can.
    const { world, run, again, abandon, advance } = harness([]);
    world.once("PUT /posts/", () => {
      throw new TypeError("offline");
    });
    await run(prepared(draftWith([], "Only words.")));
    advance(POST_SETTLED_SECS);
    world.now += POST_SETTLED_SECS;
    world.once("PUT /posts/", () => problem(429, "rate_limited", {}, { "Retry-After": "9" }));
    expect(await again()).toMatchObject({ kind: "retry", reason: "rate_limited" });
    expect(await abandon()).toEqual({ kind: "abandoned" });
    // Never sent: the store failed to keep the time of the send, so the
    // run stopped with the post signed and not sent.
    const other = harness([]);
    await expect(
      publishPost({
        crypto,
        session,
        client: createApiClient({
          baseUrl: hubUrl,
          fetch: other.world.fetch,
          signer: session.signer(clock),
        }),
        clock,
        pending: other.drafts.put(prepared(draftWith([], "Only words."))),
        bytes: async () => first,
        save: async (next) => {
          if (next.post !== null && next.post.sentAt !== null) throw new Error("the disk is full");
          return other.drafts.save(next);
        },
      }),
    ).rejects.toThrow("the disk is full");
    expect(other.drafts.current().post).toMatchObject({ sentAt: null });
    expect(other.world.sent("PUT /posts/")).toHaveLength(0);
    expect(await other.abandon()).toEqual({ kind: "abandoned" });
  });

  test("an unreachable hub leaves the value to try again", async () => {
    const { world, drafts, run, abandon } = harness();
    world.once("PUT /posts/", () => problem(422, "invalid_format", { block: 0 }));
    await run(prepared());
    world.once("DELETE /media/manifests/", () => {
      throw new TypeError("offline");
    });
    const result = await abandon();
    expect(result).toMatchObject({ kind: "retry", pending: drafts.current() });
    expect(world.manifests.size).toBe(1);
    expect(await abandon()).toEqual({ kind: "abandoned" });
    expect(world.manifests.size).toBe(0);
  });

  test("a hub that cannot say whether it has the post leaves the manifest", async () => {
    const { world, run, abandon } = harness();
    world.once("PUT /posts/", () => {
      throw new TypeError("offline");
    });
    await run(prepared());
    world.once("GET /posts/", () => problem(503, "unavailable"));
    expect(await abandon()).toMatchObject({ kind: "retry" });
    expect(world.sent("DELETE /media/manifests/")).toHaveLength(0);
  });

  test("abandoning while a run sends the post: the hub had not taken it", async () => {
    const { world, drafts, run, abandon } = harness();
    let abandoned: Abandoned | undefined;
    world.once("PUT /posts/", async () => {
      // The abandon runs while the post is in flight, before the hub takes
      // it. The hub then finds the manifest deleted, as its locks order it.
      abandoned = await abandon();
      return problem(409, "manifest_mismatch");
    });
    expect(await run(prepared())).toEqual({ kind: "superseded" });
    expect(abandoned).toEqual({ kind: "abandoned" });
    expect(world.posts.size).toBe(0);
    expect(world.manifests.size).toBe(0);
    expect(drafts.current().abandoned).toBe(true);
  });

  test("abandoning while a run sends the post: the hub took it first", async () => {
    const { world, run, abandon } = harness();
    let abandoned: Abandoned | undefined;
    world.once("PUT /posts/", async (request) => {
      const answer = world.answer(request);
      abandoned = await abandon();
      return answer;
    });
    expectPublished(await run(prepared()));
    expect(abandoned).toMatchObject({ kind: "published" });
    expect(world.posts.size).toBe(1);
    expect(world.manifests.size).toBe(1);
  });

  test("abandoning while the registration is in flight leaves no manifest, and the late copy is refused", async () => {
    const { world, drafts, run, abandon } = harness();
    let during: Abandoned | undefined;
    world.once("PUT /media/manifests/", async (request) => {
      // The abandon runs while the registration is on its way, and the hub
      // gets the registration afterwards.
      during = await abandon();
      return world.answer(request);
    });
    expect(await run(prepared())).toEqual({ kind: "superseded" });
    expect(during).toEqual({ kind: "abandoned" });
    const id = drafts.saved.find((value) => value.manifest !== null)?.manifest?.id;
    expect(world.deleted).toEqual([id]);
    expect(world.manifests.size).toBe(0);
    expect(world.sent(`PUT /media/manifests/${id}`)).toHaveLength(2);
  });

  test("a manifest never sent is not registered to be deleted", async () => {
    const { world, drafts, runWith, abandon } = harness();
    // The run stops after it stored the signed manifest, before it sent it.
    const controller = new AbortController();
    const result = await runWith(
      prepared(),
      async (next) => {
        if (next.manifest !== null) controller.abort();
        return drafts.save(next);
      },
      controller.signal,
    );
    expect(result).toMatchObject({ kind: "aborted" });
    expect(drafts.current().manifest).toMatchObject({ registered: false, sentAt: null });
    expect(await abandon()).toEqual({ kind: "abandoned" });
    expect(world.sent("PUT /media/manifests/")).toHaveLength(0);
    expect(world.sent("DELETE /media/manifests/")).toHaveLength(0);
  });

  test("a store too slow to bound the time a request is signed sends nothing", async () => {
    const { world, drafts, runWith, advance } = harness([]);
    // Each save of a send time takes 10 seconds: the signed time could be
    // later than the bound the abandon counts from.
    const result = await runWith(prepared(draftWith([], "Only words.")), async (next) => {
      if (next.post?.sentAt != null) advance(10);
      return drafts.save(next);
    });
    expect(result).toMatchObject({ kind: "retry", reason: "unexpected" });
    expect(world.sent("PUT /posts/")).toHaveLength(0);
    // Three tries, each stored before the clock moved on.
    expect(drafts.saved.filter((value) => value.post?.sentAt != null)).toHaveLength(3);
  });

  /** A value whose registration got no answer and never reached the hub, and its abandon. */
  async function lostRegistration() {
    const h = harness();
    h.world.once("PUT /media/manifests/", () => {
      throw new TypeError("offline");
    });
    expect(await h.run(prepared())).toMatchObject({ kind: "retry", reason: "network" });
    return h;
  }

  // What the hub's answer to the abandon's own registration means: the
  // hub will never take this envelope, it may take a later copy, or the
  // abandon cannot go on now (media module README, "Registering a manifest").
  test.each([
    ["manifest_deleted", 409, "abandoned"],
    ["malformed", 400, "abandoned"],
    ["manifest_id_mismatch", 400, "abandoned"],
    ["bad_signature", 403, "abandoned"],
    ["wrong_account", 403, "abandoned"],
    ["wrong_signer", 403, "abandoned"],
    ["account_deleted", 410, "abandoned"],
    ["too_large", 413, "abandoned"],
    ["expired", 422, "abandoned"],
    ["media_type_not_supported", 422, "abandoned"],
    ["image_location_metadata", 422, "abandoned"],
    ["image_over_limit", 422, "abandoned"],
    ["objects_missing", 409, "in_flight"],
    ["storage_full", 409, "in_flight"],
    ["size_mismatch", 422, "in_flight"],
    ["hash_mismatch", 422, "in_flight"],
    ["not_yet_valid", 422, "in_flight"],
    ["unsupported_location", 422, "in_flight"],
    ["newer_code", 409, "in_flight"],
    ["wrong_signer", 401, "device_not_accepted"],
    ["expired", 401, "retry"],
    ["rate_limited", 429, "retry"],
    ["unavailable", 503, "retry"],
  ])("the abandon's registration answered %s (%i): %s", async (code, status, kind) => {
    const { world, abandon } = await lostRegistration();
    world.once("PUT /media/manifests/", () => problem(status, code));
    const result = await abandon();
    expect(result.kind).toBe(kind);
    // Only a registration the hub took is deleted; a refused one needs no
    // deletion, and one the hub may still take is not deleted yet.
    expect(world.sent("DELETE /media/manifests/")).toHaveLength(0);
    expect(world.manifests.size).toBe(0);
  });

  test("a registration the hub may still take is deleted once no copy can arrive", async () => {
    const { world, drafts, abandon, advance } = await lostRegistration();
    world.once("PUT /media/manifests/", () => problem(409, "storage_full"));
    advance(40);
    expect(await abandon()).toEqual({
      kind: "in_flight",
      pending: drafts.current(),
      after: LATE_REQUEST_SECS - 40,
    });
    // 640 seconds after: a copy may still commit (10 + 300 + 1 + 30 by
    // the hub's clock, which may be 300 seconds behind the device's).
    advance(600);
    world.once("PUT /media/manifests/", () => problem(409, "storage_full"));
    expect(await abandon()).toEqual({ kind: "in_flight", pending: drafts.current(), after: 1 });
    advance(1);
    expect(await abandon()).toEqual({ kind: "abandoned" });
    // No registration then: the deletion alone settles it.
    expect(world.sent("PUT /media/manifests/")).toHaveLength(3);
    expect(world.sent("DELETE /media/manifests/")).toHaveLength(1);
  });

  test("the abandon's own registration without an answer may arrive too", async () => {
    const { world, drafts, abandon, advance } = await lostRegistration();
    advance(600);
    world.once("PUT /media/manifests/", () => {
      throw new TypeError("offline");
    });
    expect(await abandon()).toMatchObject({ kind: "retry" });
    expect(drafts.current().retired).toMatchObject([{ registered: false, sentAt: now + 600 }]);
    // 640 seconds after the run's registration, the abandon's may still
    // arrive: it registers and deletes the manifest.
    advance(40);
    expect(await abandon()).toEqual({ kind: "abandoned" });
    expect(world.deleted).toHaveLength(1);
  });

  test("an abandon after the device was signed out says so, and keeps the manifests", async () => {
    const { world, drafts, run, abandon } = harness();
    world.once("PUT /posts/", () => problem(422, "invalid_format", { block: 0 }));
    await run(prepared());
    world.once("DELETE /media/manifests/", () => problem(401, "wrong_signer"));
    expect(await abandon()).toEqual({ kind: "device_not_accepted", pending: drafts.current() });
    expect(world.manifests.size).toBe(1);
    // Signed in again, the account deletes them.
    expect(await abandon()).toEqual({ kind: "abandoned" });
    expect(world.manifests.size).toBe(0);
  });

  test("a manifest the hub keeps for a post it took means published", async () => {
    const { world, drafts, run, abandon } = harness();
    world.once("PUT /posts/", () => {
      throw new TypeError("offline");
    });
    await run(prepared());
    // The hub says it serves no such post, and then that a post names the
    // manifest: the post arrived in between.
    world.once("DELETE /media/manifests/", () => problem(409, "manifest_in_use"));
    expect(await abandon()).toEqual({ kind: "published", postId: drafts.current().post?.id });
    expect(world.sent("GET /posts/")).toHaveLength(1);
  });

  test("a run that meets its manifest deleted signs nothing new", async () => {
    const { world, run } = harness();
    world.once("PUT /media/manifests/", (request) => {
      // Deleted between the registration and its answer, by another device.
      world.answer(request);
      world.deleted.push(request.url.slice("/media/manifests/".length));
      return problem(409, "manifest_deleted");
    });
    expect(await run(prepared())).toEqual({ kind: "abandoned" });
    expect(new Set(world.sent("PUT /media/manifests/").map((r) => r.url)).size).toBe(1);
    expect(world.sent("PUT /posts/")).toHaveLength(0);
  });
});

describe("one run at a time", () => {
  test("two runs of one value at once publish one manifest and one post", async () => {
    const { world, drafts, again } = harness();
    drafts.put(prepared());
    const results = await Promise.all([again(), again()]);
    expect(results.map((r) => r.kind).sort()).toEqual(["published", "superseded"]);
    expectConverged(world);
  });

  test("a run that took the latest value from a running one stops the older", async () => {
    const { world, run, again } = harness();
    let second: PublishResult | undefined;
    world.once("PUT /media/manifests/", async (request) => {
      // Another tab reads the store while this run registers, and runs.
      second = await again();
      return world.answer(request);
    });
    expect(await run(prepared())).toEqual({ kind: "superseded" });
    expectPublished(second ?? { kind: "superseded" });
    expectConverged(world);
  });

  test("the memory store keeps one of two saves of one revision, and none once cleared", async () => {
    const store = new MemoryPendingStore();
    const value = store.put(prepared());
    const next = { ...value, revision: value.revision + 1 };
    const kept = await Promise.all([store.save(next), store.save({ ...next })]);
    expect(kept.sort()).toEqual([false, true]);
    expect(store.value).toBe(next);
    // A value made from an older one, or from none, is not kept.
    expect(await store.save({ ...value, revision: value.revision + 1 })).toBe(false);
    store.clear();
    expect(await store.save({ ...next, revision: next.revision + 1 })).toBe(false);
    expect(store.value).toBeNull();
  });

  test("a stale value sends nothing", async () => {
    const { world, drafts } = harness();
    const stale = prepared();
    drafts.put({ ...stale, revision: 3 });
    expect(
      await publishPost({
        crypto,
        session,
        client: createApiClient({
          baseUrl: hubUrl,
          fetch: world.fetch,
          signer: session.signer(clock),
        }),
        fetch: world.fetch,
        clock,
        pending: stale,
        bytes: async () => first,
        save: drafts.save,
      }),
    ).toEqual({ kind: "superseded" });
    expect(world.requests).toHaveLength(0);
  });
});

test("the request timeout the client assumes is the hub's default", () => {
  // The settings table of the root README, which a test of ws-api ties to
  // the default in the code (`the_defaults_in_the_readme_are_the_defaults`).
  const readme = readFileSync(join(__dirname, "..", "..", "..", "README.md"), "utf8");
  const row = readme
    .split("\n")
    .find((line) => line.startsWith("| `WS_API_REQUEST_TIMEOUT_SECS` |"));
  const hubDefault = row
    ?.split("|")[2]
    ?.trim()
    .match(/^`(\d+)`$/)?.[1];
  expect(Number(hubDefault)).toBe(HUB_REQUEST_TIMEOUT_SECS);
});

test("no request goes to an address that carries a user or a password", () => {
  // Built from parts, so no file holds an address with credentials.
  const at = (userinfo: string, origin: string) =>
    origin.replace("://", `://${userinfo}${String.fromCharCode(64)}`);
  for (const origin of ["https://provider.test", "http://127.0.0.1:9000"]) {
    expect(isSafeAddress(origin)).toBe(true);
    expect(isSafeAddress(at(["u", "p"].join(":"), origin))).toBe(false);
    expect(isSafeAddress(at("u", origin))).toBe(false);
    expect(isSafeAddress(at(":p", origin))).toBe(false);
  }
});
