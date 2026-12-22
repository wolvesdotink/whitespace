// Image story publishing against a fake hub and provider: the refusal
// table, abort before any request for a wrong ratio, and the checks of
// the image header and content id before the bytes leave the device.

import { createApiClient } from "@whitespace/api-client";
import {
  loadCrypto,
  publishImageStory,
  type Session,
  systemClock,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { type Fixture, loadFixture } from "./helpers.ts";
import { png } from "./png.ts";
import { hubUrl, problem, World } from "./world.ts";

let crypto: WhitespaceCrypto;
let fixture: Fixture;
let testSession: Session;

beforeAll(async () => {
  crypto = await loadCrypto();
  fixture = loadFixture();
  testSession = crypto.generateSession(fixture.account, fixture.hubRootKey);
});

function storyWorld(now = systemClock()) {
  const world = new World(now);
  const original = world.answer.bind(world);
  world.answer = (request) => {
    const { method, url } = request;
    const storyMatch = url.match(/^\/stories\/([0-9a-f]{66})$/);
    if (storyMatch !== null && method === "PUT") {
      const id = storyMatch[1] ?? "";
      return new Response(
        JSON.stringify({
          story_id: id,
          publication: "AQID",
        }),
        { status: 201, headers: { "Content-Type": "application/json" } },
      );
    }
    return original(request);
  };
  return world;
}

function draftImage(image: Uint8Array) {
  return {
    contentId: crypto.contentId(image),
    size: image.length,
    mediaType: "image/png" as const,
    width: 9,
    height: 16,
    aspectRatio: 4 as const,
  };
}

test("wrong ratio is refused before any request", () => {
  const image = png(16, 16, 1);
  const draft = {
    contentId: crypto.contentId(image),
    size: image.length,
    mediaType: "image/png" as const,
    width: 16,
    height: 16,
    aspectRatio: 1 as const,
  };
  const world = storyWorld();
  const client = createApiClient({
    baseUrl: hubUrl,
    signer: testSession.signer(),
    fetch: world.fetch,
  });
  return publishImageStory({
    crypto,
    session: testSession,
    client,
    fetch: world.fetch,
    clock: systemClock,
    image: draft,
    bytes: async () => image,
  }).then((result) => {
    expect(result.kind).toBe("refused");
    if (result.kind === "refused") expect(result.code).toBe("wrong_ratio");
    expect(world.requests).toHaveLength(0);
  });
});

test("abort ends the run", async () => {
  const image = png(9, 16, 1);
  const world = storyWorld();
  const client = createApiClient({
    baseUrl: hubUrl,
    signer: testSession.signer(),
    fetch: world.fetch,
  });
  const controller = new AbortController();
  controller.abort();
  const result = await publishImageStory({
    crypto,
    session: testSession,
    client,
    fetch: world.fetch,
    clock: systemClock,
    image: draftImage(image),
    bytes: async () => image,
    signal: controller.signal,
  });
  expect(result.kind).toBe("aborted");
});

test("wrong pixel ratio in the header is refused before upload", async () => {
  const wrongImage = png(16, 16, 1);
  const draft = {
    contentId: crypto.contentId(wrongImage),
    size: wrongImage.length,
    mediaType: "image/png" as const,
    width: 9,
    height: 16,
    aspectRatio: 4 as const,
  };
  const world = storyWorld();
  const client = createApiClient({
    baseUrl: hubUrl,
    signer: testSession.signer(),
    fetch: world.fetch,
  });
  const result = await publishImageStory({
    crypto,
    session: testSession,
    client,
    fetch: world.fetch,
    clock: systemClock,
    image: draft,
    bytes: async () => wrongImage,
  });
  expect(result.kind).toBe("refused");
  if (result.kind === "refused") expect(result.code).toBe("wrong_ratio");
});

test.each([
  ["storage_full", () => problem(409, "storage_full")],
  ["hosted_storage_off", () => problem(503, "hosted_storage_off")],
] as const)("grant refusal %s", async (expected, answer) => {
  const image = png(9, 16, 1);
  const world = storyWorld();
  world.once("POST /media/grants", () => answer());
  const client = createApiClient({
    baseUrl: hubUrl,
    signer: testSession.signer(),
    fetch: world.fetch,
  });
  const result = await publishImageStory({
    crypto,
    session: testSession,
    client,
    fetch: world.fetch,
    clock: systemClock,
    image: draftImage(image),
    bytes: async () => image,
  });
  if (expected === "hosted_storage_off") {
    expect(result.kind).toBe("retry");
    if (result.kind === "retry") expect(result.reason).toBe("unavailable");
  } else {
    expect(result.kind).toBe("refused");
    if (result.kind === "refused") expect(result.code).toBe(expected);
  }
});

test.each([
  ["delisted", () => problem(403, "delisted")],
  ["account_not_served", () => problem(403, "account_not_served")],
  ["too_large", () => problem(413, "too_large")],
] as const)("upload refusal %s", async (expected, answer) => {
  const image = png(9, 16, 1);
  const world = storyWorld();
  world.once("POST provider:/v1/uploads", () => answer());
  const client = createApiClient({
    baseUrl: hubUrl,
    signer: testSession.signer(),
    fetch: world.fetch,
  });
  const result = await publishImageStory({
    crypto,
    session: testSession,
    client,
    fetch: world.fetch,
    clock: systemClock,
    image: draftImage(image),
    bytes: async () => image,
  });
  expect(result.kind).toBe("refused");
  if (result.kind === "refused") expect(result.code).toBe(expected);
});

test.each([
  ["image_location_metadata", () => problem(422, "image_location_metadata")],
  ["image_malformed", () => problem(422, "image_malformed")],
  ["image_truncated", () => problem(422, "image_truncated")],
  ["media_type_not_supported", () => problem(422, "media_type_not_supported")],
] as const)("registration scan refusal %s", async (expected, answer) => {
  const image = png(9, 16, 1);
  const world = storyWorld();
  world.once("PUT /media/manifests", () => answer());
  const client = createApiClient({
    baseUrl: hubUrl,
    signer: testSession.signer(),
    fetch: world.fetch,
  });
  const result = await publishImageStory({
    crypto,
    session: testSession,
    client,
    fetch: world.fetch,
    clock: systemClock,
    image: draftImage(image),
    bytes: async () => image,
  });
  expect(result.kind).toBe("refused");
  if (result.kind === "refused") expect(result.code).toBe(expected);
});

test.each([
  ["not_yet_valid on the story (422)", () => problem(422, "not_yet_valid"), "device_clock"],
  [
    "rate_limited (429)",
    () => problem(429, "rate_limited", {}, { "Retry-After": "5" }),
    "retry:rate_limited",
  ],
  [
    "unavailable (503)",
    () => problem(503, "unavailable", {}, { "Retry-After": "3" }),
    "retry:unavailable",
  ],
] as const)("story publish refusal: %s", async (_label, answer, expected) => {
  const image = png(9, 16, 1);
  const world = storyWorld();
  world.once("PUT /stories", () => answer());
  const client = createApiClient({
    baseUrl: hubUrl,
    signer: testSession.signer(),
    fetch: world.fetch,
  });
  const result = await publishImageStory({
    crypto,
    session: testSession,
    client,
    fetch: world.fetch,
    clock: systemClock,
    image: draftImage(image),
    bytes: async () => image,
  });
  if (expected.startsWith("retry:")) {
    expect(result.kind).toBe("retry");
    if (result.kind === "retry") expect(result.reason).toBe(expected.slice(6));
  } else {
    expect(result.kind).toBe("refused");
    if (result.kind === "refused") expect(result.code).toBe(expected);
  }
});

test("expired on the story is retried once then refused", async () => {
  const image = png(9, 16, 1);
  const world = storyWorld();
  let storyPuts = 0;
  const original = world.answer.bind(world);
  world.answer = (request) => {
    if (request.method === "PUT" && request.url.startsWith("/stories/")) {
      storyPuts += 1;
      return problem(422, "expired");
    }
    return original(request);
  };
  const client = createApiClient({
    baseUrl: hubUrl,
    signer: testSession.signer(),
    fetch: world.fetch,
  });
  const result = await publishImageStory({
    crypto,
    session: testSession,
    client,
    fetch: world.fetch,
    clock: systemClock,
    image: draftImage(image),
    bytes: async () => image,
  });
  expect(result.kind).toBe("refused");
  if (result.kind === "refused") expect(result.code).toBe("expired");
  expect(storyPuts).toBe(2);
});

test("bytes that do not match the content id are refused", async () => {
  const image = png(9, 16, 1);
  const other = png(9, 16, 2);
  const draft = draftImage(image);
  const world = storyWorld();
  const client = createApiClient({
    baseUrl: hubUrl,
    signer: testSession.signer(),
    fetch: world.fetch,
  });
  const result = await publishImageStory({
    crypto,
    session: testSession,
    client,
    fetch: world.fetch,
    clock: systemClock,
    image: draft,
    bytes: async () => other,
  });
  expect(result.kind).toBe("refused");
  if (result.kind === "refused") expect(result.code).toBe("bytes_changed");
});
