// A person's side of the proof: signs up, posts a photo and videos, reads
// them back and deletes an account, with the client core the apps use, against
// the hub's public address. State between the steps lives in the file STATE
// names. INVITATION is the link that lets `publish` in. `film` posts a video of
// the media module's fixtures as anna, and `versions` waits until a viewer can
// load it in these sizes and no other. `staff-key` makes a staff key and prints
// its id and its public part, and `ops` reads the servers with it from ws-ops as
// that member, and prints the code of the refusal. `programs` prints which
// program runs on which server in which version, as ws-ops answers that member.
//
//   node client.mjs publish | delete <name> | check <name>... --gone <name>...
//   node client.mjs film <fixture> | versions <fixture> <width>x<height>...
//   node client.mjs staff-key | ops <staff id> | programs <staff id>

import assert from "node:assert/strict";
import dns from "node:dns";
import { readFileSync, writeFileSync } from "node:fs";
import { createApiClient } from "../../packages/api-client/src/index.ts";
import { cleanVideo } from "../../packages/crypto/src/generated/ws_ffi.js";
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
const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** Posts `blocks`, whose files are `files` by content id, and answers the id of the post. */
async function send({ session, client }, blocks, files) {
  const draft = core.preparePost(crypto, { language: "en", blocks });
  assert(draft.ok, JSON.stringify(draft));
  const store = new core.MemoryPendingStore();
  const { save } = store;
  const bytes = async (id) => files[id];
  const given = { crypto, session, client, clock: core.systemClock, bytes, save };
  let result = await core.publishPost({ ...given, pending: store.put(draft.pending) });
  // The hub has not looked at a file yet.
  for (let tries = 0; result.reason === "scan_pending" && tries < 20; tries++) {
    await pause((result.after ?? 1) * 1000);
    result = await core.publishPost({ ...given, pending: result.pending });
  }
  assert.equal(result.kind, "published", JSON.stringify(result));
  return result.postId;
}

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
  const post = await send(
    made,
    [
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
    { [crypto.contentIdText(image)]: image },
  );
  const record = core.toBase64Url(await store.get("account"));
  return { made, account: made.session.accountText, record, post, seed };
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
    await pause(300);
  }
}

async function signedIn({ record }) {
  const store = new core.MemorySecretStore();
  await store.set("account", core.fromBase64(record));
  const session = await core.loadSession(crypto, store, hubRootKey);
  assert(session);
  const client = createApiClient({ baseUrl, signer: session.signer(core.systemClock) });
  return { store, session, client };
}

async function remove({ account, record }) {
  const { store, client } = await signedIn({ record });
  const root = await core.loadRootKey(crypto, store);
  const { body } = root.deleteAccount(core.fromHex(account), hubRootKey, core.systemClock());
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

/** Posts a fixture as the app does: its clean copy, and a poster of its size. */
async function film(person, fixture) {
  const { encodeJpeg } = await import("../../apps/mobile/src/testing/nodePhotos.ts");
  const media = new URL("../../crates/modules/media/tests/fixtures/", import.meta.url);
  const source = new Uint8Array(readFileSync(new URL(`${fixture}.mp4`, media)));
  const copy = [];
  const { file, width, height } = cleanVideo(
    {
      sourceLength: source.length,
      readSource: (offset, length) => source.slice(offset, offset + length),
      writeCopy: (piece) => copy.push(piece.slice()),
    },
    600,
  );
  const poster = encodeJpeg({ width, height, rgb: new Uint8Array(width * height * 3).fill(90) });
  const video = {
    contentId: core.fromHex(file.contentIdText),
    size: file.size,
    width,
    height,
    durationMillis: file.durationMillis,
    poster: crypto.contentId(poster),
    posterSize: poster.length,
  };
  const files = {
    [file.contentIdText]: new Blob(copy),
    [crypto.contentIdText(poster)]: poster,
  };
  return send(await signedIn(person), [{ kind: "video", video }], files);
}

/** The sizes in which a viewer gets the video of `postId`, with every object verified and loaded. */
async function sizes(postId) {
  const viewer = crypto.createViewerState(hubRootKey, core.systemClock);
  assert.equal((await core.readPost({ client: unsigned, viewer, postId })).kind, "verified");
  const { data } = await unsigned.get("/posts/{post_id}", { path: { post_id: postId } });
  const [{ source, derivation, locations }] = data.derivations;
  const given = {
    record: core.fromBase64(data.publication),
    post: core.fromBase64(data.post),
    manifest: core.fromBase64(data.manifest),
    standings: data.directory.key_standings.map(core.fromBase64),
    requestedPost: core.fromHex(postId),
  };
  const addresses = core.directoryAddresses(unsigned, viewer);
  const named = locations.map((location) => location.provider_id);
  let playlists = "";
  for (const part of viewer.verifyDerivation(given, source, core.fromBase64(derivation))) {
    const image = { original: part.contentId, size: part.size, mediaType: null, locations: named };
    const loaded = await core.downloadImage({ crypto, image, addresses });
    assert(loaded.ok, JSON.stringify(loaded));
    if (part.playlist) playlists += new TextDecoder().decode(loaded.bytes);
  }
  return Array.from(playlists.matchAll(/RESOLUTION=(\d+x\d+)/g), ([, size]) => size);
}

const [command, ...names] = process.argv.slice(2);
if (command === "publish") {
  const [anna, { made, ...ben }] = [await publish("anna", 1), await publish("ben", 2)];
  await answer(made, anna.post);
  delete anna.made;
  writeFileSync(STATE, JSON.stringify({ anna, ben }));
} else if (command === "delete") {
  await remove(state()[names[0]]);
} else if (command === "staff-key") {
  const key = crypto.generateStaffKey();
  const staff = core.toBase64Url(key.exportForDeviceStorage());
  writeFileSync(STATE, JSON.stringify({ ...state(), staff }));
  console.log(core.toHex(key.keyId), core.toHex(core.fromBase64(key.verifyingKeyText)));
} else if (command === "ops" || command === "programs") {
  const key = crypto.restoreStaffKey(core.fromBase64(state().staff));
  const signer = key.staffSigner({ hubRootKey, staffId: names[0] });
  const ops = new core.StaffOpsClient({ baseUrl: "https://ops.example.org", signer });
  if (command === "programs") {
    const { data, error } = await ops.programs();
    assert(data, `${error}`);
    for (const { name, host, version, silent } of data.programs) {
      console.log(name, host, version, silent ? "silent" : "runs");
    }
  } else {
    const { error } = await ops.servers();
    console.log(error?.kind === "problem" ? error.read().code : `${error}`);
  }
} else if (command === "film") {
  const { films, ...people } = state();
  const post = await film(people.anna, names[0]);
  writeFileSync(STATE, JSON.stringify({ ...people, films: { ...films, [names[0]]: post } }));
} else if (command === "versions") {
  const [fixture, ...expected] = names;
  let found = await sizes(state().films[fixture]);
  for (let tries = 0; found.length < expected.length && tries < 120; tries++) {
    await pause(1000);
    found = await sizes(state().films[fixture]);
  }
  assert.deepEqual(found.sort(), expected.sort());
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
