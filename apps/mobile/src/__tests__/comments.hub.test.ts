// The session's read of a post's comments against the real hub, with its
// stand-in reviewer: the account's own comment verifies against the root key
// this device holds, and the hub is never asked for that key. Run with
// `pnpm test:hub`.

import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import * as core from "@whitespace/crypto";
import { startHub, stopAllHubs } from "@whitespace/crypto/test-hub";
import { SessionController } from "../session/controller";
import { nodeFetch } from "../testing/nodeFetch";
import { publishText } from "../testing/publish";
import { environmentFor, newDevice } from "../testing/session";

afterAll(async () => {
  await stopAllHubs();
});

it("verifies the account's own comment with the root key it holds, without asking the hub for it", async () => {
  const hub = await startHub({ env: { WS_TEST_HUB_REVIEWER: "pass" } });
  const paths: string[] = [];
  const recording: FetchFunction = (input, init) => {
    paths.push(new URL(input).pathname);
    return nodeFetch(input, init);
  };
  const device = newDevice();
  const controller = new SessionController(
    environmentFor(device, { fetch: recording, hubRootKey: hub.rootKey, baseUrl: hub.url }),
  );
  await controller.start();
  await controller.create();
  const state = controller.getState();
  if (state.status !== "signed_in") throw new Error(state.status);
  const { api } = state;
  const postId = await publishText(api, "A post to answer.");

  // The account comments on its own post, signed with this device's key.
  const crypto = await core.loadCrypto();
  const session = await core.loadSession(crypto, device.store, hub.rootKey);
  if (session === null) throw new Error("no session in the store");
  const comment = session.signComment(core.fromHex(postId), "Answering myself.", {
    createdAt: core.systemClock(),
  });
  const client = createApiClient({
    baseUrl: hub.url,
    signer: session.signer(),
    allowCleartextSigning: true,
    fetch: nodeFetch,
  });
  expect(await core.sendComment({ client, comment })).toMatchObject({ ok: true });

  const signal = new AbortController().signal;
  let tries = 0;
  while (true) {
    const page = await api.readComments(postId, null, signal);
    if (!page.ok || page.value === null) throw new Error("the comments did not read");
    if (page.value.comments.length > 0) {
      expect(page.value).toMatchObject({
        comments: [{ id: comment.commentIdText, writer: api.account, text: "Answering myself." }],
        failed: false,
        nextCursor: null,
      });
      break;
    }
    if (++tries > 100) throw new Error("the comment was not published");
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  expect(paths.filter((path) => path.endsWith("/root-key"))).toEqual([]);
});
