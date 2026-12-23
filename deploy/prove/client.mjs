// A person's side of the proof: signs up, posts a photo, reads it back and
// deletes an account, with the client core the apps use, against the hub's
// public address. State between the steps lives in the file STATE names.
// INVITATION is the link that lets `publish` in.
//
//   node client.mjs publish | delete <name> | check <name>... --gone <name>...

import assert from "node:assert/strict";
import dns from "node:dns";
import { readFileSync, writeFileSync } from "node:fs";
import { createApiClient } from "../../packages/api-client/src/index.ts";
import * as core from "../../packages/crypto/src/index.ts";
import { png } from "../../packages/crypto/test/png.ts";

const { HUB_IP, STATE, ROOT_PUBLIC, INVITATION: invitation } = process.env;
const baseUrl = "https://hub.example.org";
const hubRootKey = new Uint8Array(readFileSync(ROOT_PUBLIC));
const lookup = dns.lookup;
dns.lookup = (name, options, done) =>
  lookup(name.endsWith(".example.org") ? HUB_IP : name, options, done);

const crypto = await core.loadCrypto();
const state = () => JSON.parse(readFileSync(STATE, "utf8"));
const unsigned = createApiClient({ baseUrl });

async function publish(name, seed) {
  const store = new core.MemorySecretStore();
  const text = await unsigned.get("/legal/{document}/{language}", {
    path: { document: "terms", language: "en" },
  });
  assert(text.ok, text.error?.message);
  const terms = { text: text.data, minimumAge: 16 };
  const made = await core.createAccount(crypto, { baseUrl, hubRootKey, store, terms, invitation });
  assert(made.ok, `${name}: ${made.step} ${made.error?.message}`);
  assert(await core.finalizeAccount(crypto, store, hubRootKey, made.record));
  const image = png(16, 16, seed);
  const draft = core.preparePost(crypto, {
    language: "en",
    blocks: [
      { kind: "text", text: `A photo of ${name}.` },
      {
        kind: "image",
        image: {
          contentId: crypto.contentId(image),
          size: image.length,
          mediaType: "image/png",
          width: 16,
          height: 16,
          aspectRatio: 1,
          altText: "Stripes.",
        },
      },
    ],
  });
  assert(draft.ok);
  const pending = new core.MemoryPendingStore();
  const result = await core.publishPost({
    crypto,
    session: made.session,
    client: made.client,
    clock: core.systemClock,
    pending: pending.put(draft.pending),
    bytes: async () => image,
    save: (next) => pending.save(next),
  });
  assert.equal(result.kind, "published", JSON.stringify(result));
  const record = core.toBase64Url(await store.get("account"));
  return { made, account: made.session.accountText, record, post: result.postId, seed };
}

/** Ben reports anna's post and comments on it, and the comment gets through its review. */
async function answer({ session, client }, post_id) {
  const at = { language: "en", createdAt: core.systemClock() };
  const comment = session.signComment(core.fromHex(post_id), "Fine stripes.", at);
  assert((await core.sendComment({ client, comment })).ok);
  const report = { post_id, category: "other", ground: "illegal", explanation: "Stripes." };
  const by = { good_faith: true, name: "Ben Example", email: "ben@example.org" };
  assert((await client.post("/moderation/reports", { body: { ...report, ...by } })).ok);
  const viewer = crypto.createViewerState(hubRootKey, core.systemClock);
  const read = () => core.readPostComments({ client: unsigned, viewer, postId: post_id });
  for (let tries = 0; (await read()).comments?.length !== 1; tries++) {
    assert(tries < 200, "the comment still waits");
    await new Promise((resolve) => setTimeout(resolve, 300));
  }
}

async function remove({ account, record }) {
  const store = new core.MemorySecretStore();
  await store.set("account", core.fromBase64(record));
  const root = await core.loadRootKey(crypto, store);
  const { body } = root.deleteAccount(core.fromHex(account), hubRootKey, core.systemClock());
  const session = await core.loadSession(crypto, store, hubRootKey);
  assert(session);
  const client = createApiClient({ baseUrl, signer: session.signer(core.systemClock) });
  const answer = await client.post("/identity/accounts/{account}/deletion", {
    path: { account },
    body,
  });
  assert(answer.ok, answer.error?.message);
}

/** The post as a viewer sees it, verified, and the photo's bytes from the hub's storage. */
async function serves({ account, post, seed }) {
  const image = png(16, 16, seed);
  const viewer = crypto.createViewerState(hubRootKey, core.systemClock);
  const read = await core.readPost({ client: unsigned, viewer, postId: post, author: account });
  const url = `${baseUrl}/hosted-storage/v1/objects/${crypto.contentIdText(image)}`;
  const photo = await fetch(url);
  const bytes = Buffer.from(await photo.arrayBuffer());
  return { post: read.kind, photo: photo.ok && bytes.equals(image) };
}

const [command, ...names] = process.argv.slice(2);
if (command === "publish") {
  const [anna, { made, ...ben }] = [await publish("anna", 1), await publish("ben", 2)];
  await answer(made, anna.post);
  delete anna.made;
  writeFileSync(STATE, JSON.stringify({ anna, ben }));
} else if (command === "delete") {
  await remove(state()[names[0]]);
} else {
  const gone = names.indexOf("--gone");
  for (const [at, name] of names.entries()) {
    if (at === gone) continue;
    const person = state()[name];
    const deletion = await unsigned.get("/identity/accounts/{account}/deletion", {
      path: { account: person.account },
    });
    const here = gone < 0 || at < gone;
    assert.equal(deletion.ok, !here, `${name} deleted`);
    const expected = here ? { post: "verified", photo: true } : { post: "not_found", photo: false };
    assert.deepEqual(await serves(person), expected, name);
  }
}
