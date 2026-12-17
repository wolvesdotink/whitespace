// Publishing a post with images against a fake hub and provider: every
// answer the binding and the API describe ends in a typed result, and every
// run that stopped, for whatever reason, converges when run again.

import { createApiClient } from "@whitespace/api-client";
import {
  abandonPost,
  type Clock,
  loadCrypto,
  type PendingPost,
  type PostDraft,
  type PublishResult,
  preparePost,
  publishPost,
  revisePost,
  type Session,
  type WhitespaceCrypto,
} from "../src/index.ts";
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

function prepared(draft: PostDraft = draftWith([first, second])): PendingPost {
  const result = preparePost(crypto, draft);
  if (!result.ok) throw new Error(`the draft is refused: ${result.fault.code}`);
  return result.pending;
}

interface Harness {
  world: World;
  saved: PendingPost[];
  run: (pending: PendingPost, signal?: AbortSignal) => Promise<PublishResult>;
}

function harness(images: readonly Uint8Array[] = [first, second]): Harness {
  const world = new World(now);
  const saved: PendingPost[] = [];
  const client = createApiClient({
    baseUrl: hubUrl,
    fetch: world.fetch,
    signer: session.signer(clock),
  });
  const byId = new Map(images.map((bytes) => [crypto.contentIdText(bytes), bytes]));
  const run = (pending: PendingPost, signal?: AbortSignal) =>
    publishPost({
      crypto,
      session,
      client,
      fetch: world.fetch,
      clock,
      pending,
      bytes: async (id) => byId.get(id) ?? new Uint8Array(),
      save: async (value) => {
        // What the app's draft store would write, read back.
        saved.push(JSON.parse(JSON.stringify(value)) as PendingPost);
      },
      ...(signal !== undefined && { signal }),
    });
  return { world, saved, run };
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
  const saved: PendingPost[] = [];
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
      pending: prepared(),
      bytes: async (id) => (id === crypto.contentIdText(first) ? first : second),
      save: async (value) => {
        saved.push(value);
      },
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

  test("storage_full needs the person", async () => {
    const { world, run } = harness();
    world.once("POST /media/grants", () => problem(409, "storage_full"));
    expect(await run(prepared())).toMatchObject({
      kind: "refused",
      refusal: { code: "storage_full", objects: [], block: null },
    });
  });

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
      save: async () => undefined,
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

  test("replacing a refused image gives up the manifest, which the next run deletes", async () => {
    const { world, saved, run } = harness([first, second, picture(3)]);
    world.once("PUT /media/manifests/", (request) => {
      world.answer(request);
      return problem(422, "image_location_metadata", { objects: [crypto.contentIdText(first)] });
    });
    await run(prepared());
    const stopped = saved.at(-1);
    if (stopped === undefined) throw new Error("nothing saved");
    const revised = revisePost(crypto, stopped, draftWith([picture(3), second]));
    if (!revised.ok) throw new Error("the revision is refused");
    expect(revised.pending.retired).toEqual([stopped.manifest?.id]);
    expect(revised.pending.uploads[crypto.contentIdText(second)]).toEqual({ step: "held" });
    expectPublished(await run(revised.pending));
    expect(world.deleted).toEqual([stopped.manifest?.id]);
    expect(world.manifests.size).toBe(1);
    // The kept image was not uploaded again.
    expect(world.sent("POST provider:/v1/uploads")).toHaveLength(3);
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

  test("a manifest deleted elsewhere is signed again", async () => {
    const { world, run } = harness();
    world.once("PUT /media/manifests/", () => problem(409, "manifest_deleted"));
    expectPublished(await run(prepared()));
    expect(new Set(world.sent("PUT /media/manifests/").map((r) => r.url)).size).toBe(2);
    expect(world.manifests.size).toBe(1);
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

  test("a refusal clears the signed post, so the draft can change", async () => {
    const { world, saved, run } = harness();
    world.once("PUT /posts/", () => problem(409, "post_deleted"));
    expect(await run(prepared())).toMatchObject({
      kind: "refused",
      refusal: { code: "post_deleted" },
    });
    expect(saved.at(-1)?.post).toBeNull();
    world.once("PUT /posts/", () => problem(422, "too_long", { block: 0 }));
    expect(await run(prepared())).toMatchObject({
      kind: "refused",
      refusal: { code: "too_long", block: 0 },
    });
  });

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

test("text, alt text and language change without a new manifest", async () => {
  const { world, saved, run } = harness();
  world.once("PUT /posts/", () => problem(422, "invalid_format", { block: 0 }));
  await run(prepared());
  const stopped = saved.at(-1) ?? prepared();
  const revised = revisePost(crypto, stopped, draftWith([first, second], "Better words."));
  if (!revised.ok) throw new Error("refused");
  expect(revised.pending.manifest).toEqual(stopped.manifest);
  expectPublished(await run(revised.pending));
  expect(world.manifests.size).toBe(1);
  expect(world.posts.size).toBe(1);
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

describe("abandoning", () => {
  test("deletes the manifest and every manifest given up", async () => {
    const { world, saved, run } = harness();
    world.once("PUT /posts/", () => problem(422, "invalid_format", { block: 0 }));
    await run(prepared());
    const stopped = saved.at(-1) ?? prepared();
    const client = createApiClient({
      baseUrl: hubUrl,
      fetch: world.fetch,
      signer: session.signer(clock),
    });
    expect(await abandonPost(client, stopped)).toEqual({ kind: "abandoned" });
    expect(world.manifests.size).toBe(0);
    // Again, after a lost answer: the manifest is gone, which is the same.
    expect(await abandonPost(client, stopped)).toEqual({ kind: "abandoned" });
  });

  test("a published post keeps its manifest", async () => {
    const { world, saved, run } = harness();
    world.lose("PUT /posts/");
    await run(prepared());
    const stopped = saved.at(-1) ?? prepared();
    const client = createApiClient({
      baseUrl: hubUrl,
      fetch: world.fetch,
      signer: session.signer(clock),
    });
    world.once("DELETE /media/manifests/", () => problem(409, "manifest_in_use"));
    expect(await abandonPost(client, stopped)).toEqual({
      kind: "published",
      postId: stopped.post?.id,
    });
  });

  test("an unreachable hub leaves the value to try again", async () => {
    const { world, saved, run } = harness();
    world.once("PUT /posts/", () => problem(422, "invalid_format", { block: 0 }));
    await run(prepared());
    const stopped = saved.at(-1) ?? prepared();
    const client = createApiClient({
      baseUrl: hubUrl,
      fetch: world.fetch,
      signer: session.signer(clock),
    });
    world.once("DELETE /media/manifests/", () => {
      throw new TypeError("offline");
    });
    expect(await abandonPost(client, stopped)).toMatchObject({ kind: "retry", pending: stopped });
  });
});
