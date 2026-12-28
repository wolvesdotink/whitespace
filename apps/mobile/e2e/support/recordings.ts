// A post with a video, a recording and a video of a minute, for a visitor. The hub takes no such
// post yet, so the signed fixtures of crates/ws-ffi answer in its place, and
// the app's scripts get the root key of the hub that signed them. The page
// runs under the policy that deploy/ sends.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { fromHex, loadCrypto, unixSeconds } from "@whitespace/crypto";
import { appDir } from "../harness/paths";
import type { Stack } from "../harness/stack";
import { openApp } from "./app";

const read = (path: string) => readFileSync(join(appDir, "../..", path), "utf8");
const fixture = (name: string) => JSON.parse(read(`packages/crypto/test/fixtures/${name}.json`));
const encoded = (hex: string) => Buffer.from(hex, "hex").toString("base64url");

/** What the hub and the provider answer from now on. A test changes it. */
export interface Answers {
  gone: boolean;
  /** The object whose bytes the provider changes, by its place in the fixture. */
  altered: number | null;
  /** The object the provider is asked for and does not send before `sent`. */
  held: number | null;
  sent: Promise<void>;
  /** Whether the provider answers, has too much to do, breaks the connection or stays silent. */
  provider: "answers" | "busy" | "breaks" | "silent";
  /** Whether the hub has a relay, and whether that gets the file from the provider. */
  relay: "off" | "brings" | "fails";
}

/**
 * Opens the post, whose long video has three smaller versions if `converted`, and gives the
 * answers and the objects fetched so far, from the provider and through the hub's relay, by
 * their place in the fixture.
 */
export async function openRecordings(
  page: Page,
  { url, hubRootKey }: Stack,
  converted = false,
  relay: Answers["relay"] = "off",
) {
  const viewer = fixture("viewer");
  const { post, objects, ...fixed } = fixture("recordings");
  const derivations: string[] = fixed.derivations;
  if (converted) derivations.splice(2, 1, fixed.converted);
  const crypto = await loadCrypto();
  const state = crypto.createViewerState(fromHex(viewer.hub_root_key), () =>
    unixSeconds(viewer.now),
  );
  for (const one of viewer.hub_key_certificates) state.addHubKeyCertificate(fromHex(one));
  state.pinRootKey(fromHex(viewer.account), fromHex(viewer.root_key_statement), []);
  const { blocks } = state.verifyPost({
    record: fromHex(post.record),
    post: fromHex(post.post),
    manifest: fromHex(post.manifest),
    standings: [fromHex(post.standing)],
  });
  const sources = blocks.flatMap(({ recordingOriginal }) => recordingOriginal ?? []);
  const stored: Buffer[] = objects.map((hex: string) => Buffer.from(hex, "hex"));
  const ids = stored.map((bytes) => crypto.contentIdText(bytes));

  const answers: Answers = {
    gone: false,
    altered: null,
    held: null,
    sent: new Promise(() => undefined),
    provider: "answers",
    relay,
  };
  const fetched: number[] = [];
  const relayed: number[] = [];
  const directory = {
    key_standings: [encoded(post.standing)],
    hub_key_certificates: viewer.hub_key_certificates.map(encoded),
  };
  const postAnswer = () => ({
    post_id: post.post_id,
    post: encoded(post.post),
    publication: encoded(post.record),
    manifest: encoded(post.manifest),
    delisted: [],
    display_hints: [],
    directory,
    derivations: sources.map((source, i) => ({
      source,
      derivation: encoded(derivations[i] ?? ""),
      locations: [{ provider_id: viewer.provider.id, base_url: "https://media.example" }],
      delisted: [],
      // The recording alone has peaks: a second that gets louder.
      ...(i === 1 && {
        peaks: Buffer.from(Array.from({ length: 200 }, (_, at) => at)).toString("base64url"),
      }),
    })),
  });
  const hub: Record<string, () => unknown> = {
    [`/posts/${post.post_id}`]: postAnswer,
    [`/comments/by-post/${post.post_id}`]: () => ({ comments: [], directory }),
    [`/directory/accounts/${viewer.account}/root-key`]: () => ({
      statement: encoded(viewer.root_key_statement),
      changes: [],
    }),
    [`/directory/providers/${viewer.provider.id}`]: () => ({
      entry: encoded(viewer.provider.entry),
    }),
  };
  const policy = /"(default-src[^"]+)"/.exec(read("deploy/files/Caddyfile"))?.[1] ?? "";
  await page.clock.setFixedTime(viewer.now * 1000);
  await page.route(`${url}/**`, async (route) => {
    const { pathname } = new URL(route.request().url());
    const answer = hub[pathname];
    if (answers.gone && pathname.startsWith("/posts/")) {
      const json = { code: "post_not_found", title: "Gone", status: 404, type: "about:blank" };
      return route.fulfill({ status: 404, contentType: "application/problem+json", json });
    }
    if (answer !== undefined) return route.fulfill({ json: answer() });
    if (answers.relay !== "off" && pathname.startsWith(`/media/relay/${post.post_id}/`)) {
      const place = ids.findIndex((id) => pathname.endsWith(id));
      relayed.push(place);
      if (answers.relay === "brings") return route.fulfill({ body: stored[place] ?? "" });
      const json = { code: "unavailable", title: "Away", status: 503, type: "about:blank" };
      return route.fulfill({ status: 503, contentType: "application/problem+json", json });
    }
    const page = pathname.startsWith("/post-comments/");
    if (!page && !pathname.endsWith(".js")) return route.fallback();
    const response = await route.fetch();
    const body = (await response.text()).replaceAll(hubRootKey, encoded(viewer.hub_root_key));
    const headers = { ...response.headers(), "content-security-policy": policy };
    return route.fulfill({ response, body, headers });
  });
  await page.route(/^https:\/\/(media|backup)\.example\//, async (route) => {
    const place = ids.findIndex((id) => route.request().url().endsWith(id));
    fetched.push(place);
    if (answers.provider === "silent") return;
    if (place === answers.held) await answers.sent;
    if (answers.provider === "breaks") return route.abort("connectionreset");
    const headers = { "access-control-allow-origin": "*" };
    if (answers.provider === "busy") return route.fulfill({ status: 503, headers });
    const body = Buffer.from(stored[place] ?? []);
    if (place === answers.altered) body.writeUInt8(body.readUInt8(100) ^ 1, 100);
    return route.fulfill({ body, headers });
  });
  await openApp(page, `/post-comments/${post.post_id}`);
  return { answers, fetched, relayed, stored };
}
