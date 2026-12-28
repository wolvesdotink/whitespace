// What lies on somebody's own computer: nothing asks it before a yes, a yes
// holds for one person at one computer, and one that fails is left alone
// for a while.

import type { ProviderHeard } from "@whitespace/crypto";
import type { ImageRead, PostImage } from "../images/read";
import {
  type ImageState,
  ImageStore,
  NODE_PAUSE_MS,
  PREVIEW_AFTER_MS,
  type ReadPreview,
  type RelayImage,
} from "../state/images";
import { NodeChoices, storedNodes } from "../state/nodeChoices";
import { NODE, photo } from "../testing/memoryApi";
import { memoryStorage } from "../testing/memoryStorage";

const OWN = "a".repeat(32);
const at = (original: string, account = "b".repeat(32), provider = NODE): PostImage => ({
  ...photo(original),
  account,
  locations: [provider],
});

beforeEach(() => jest.useFakeTimers());
afterEach(() => jest.useRealTimers());
const settle = () => jest.advanceTimersByTimeAsync(0);

/** A store that reads through its gate, and the requests that got past it, which the test answers. */
function harness(nodes = new NodeChoices(OWN), relay?: RelayImage, preview?: ReadPreview) {
  const sent: string[] = [];
  const answers = new Map<string, (heard: ProviderHeard) => void>();
  const failed: ImageRead = { kind: "failed", failure: "unreachable" };
  const store = new ImageStore(
    async ({ original, locations: [provider = ""] }, signal, gate) => {
      const giveBack = await gate(provider, provider !== "hub", signal);
      if (giveBack === null) return failed;
      sent.push(original);
      const heard = await new Promise<ProviderHeard>((resolve) => answers.set(original, resolve));
      giveBack(heard);
      if (heard !== "answered") return failed;
      const image = { uri: original, width: 1, height: 1, bytes: 1, release: () => {} };
      return { kind: "shown", image, hintsFit: false };
    },
    { nodes, ...(relay !== undefined && { relay }), ...(preview !== undefined && { preview }) },
  );
  const answer = async (original: string, heard: ProviderHeard) => {
    answers.get(original)?.(heard);
    await settle();
  };
  return { store, nodes, sent, answer };
}

const AWAY: ImageState = { kind: "failed", failure: "away", retry: false };

it("sends nothing to a person's own computer before a yes, which counts for all their photos there", async () => {
  const { store, nodes, sent, answer } = harness();
  const other = "c".repeat(32);
  const moved = "f".repeat(64);
  const asks = [at("p1"), at("p2"), at("p3"), at("other", other), at("moved", undefined, moved)];
  for (const image of [...asks, at("hosted", undefined, "hub"), at("own", OWN)]) store.want(image);
  await settle();
  // The hub's storage and the reader's own computer need no answer.
  expect(sent).toEqual(["hosted", "own"]);
  expect(asks.map(store.stateOf)).toEqual(
    asks.map(({ locations: [provider] }) => ({ kind: "asks", provider })),
  );
  await answer("own", "answered");
  nodes.allow("b".repeat(32), NODE, false);
  await settle();
  expect(sent).toEqual(["hosted", "own", "p1", "p2"]);
  // Taken back while the third waits its turn.
  nodes.forget("b".repeat(32));
  await answer("p1", "answered");
  expect(sent).toHaveLength(4);
  expect(store.stateOf(at("p3"))).toEqual({ kind: "asks", provider: NODE });
  expect(store.stateOf(at("p1")).kind).toBe("shown");
});

it("keeps an answer on the device only if the person says always, for every tab", () => {
  const storage = storedNodes(memoryStorage()).of(OWN);
  const here = new NodeChoices(OWN, storage);
  const tab = new NodeChoices(OWN, storage);
  here.allow("b", NODE, false);
  here.allow("c", NODE, true);
  expect(["b", "c"].map((account) => here.allows(account, NODE))).toEqual([true, true]);
  expect(["b", "c"].map((account) => tab.allows(account, NODE))).toEqual([false, true]);
  expect(here.getSnapshot()).toEqual(["c", "b"]);
  tab.forget("c");
  expect(here.allows("c", NODE)).toBe(false);
});

it("leaves a computer alone for ten minutes after three failures in a row, then loads by itself", async () => {
  const { store, nodes, sent, answer } = harness();
  nodes.allow("b".repeat(32), NODE, false);
  const photos = ["p1", "p2", "p3", "p4", "p5"].map((id) => at(id));
  for (const image of photos) store.want(image);
  await settle();
  // An answer between two failures starts the count again.
  for (const [id, heard] of [
    ["p1", "failed"],
    ["p2", "answered"],
    ["p3", "failed"],
    ["p4", "stopped"],
  ] as const) {
    await answer(id, heard);
  }
  store.retry(at("p1"));
  await settle();
  await answer("p1", "failed");
  expect(store.stateOf(at("p1"))).toEqual({ kind: "failed", failure: "unreachable", retry: true });
  await answer("p5", "failed");
  expect(["p1", "p3", "p5"].map((id) => store.stateOf(at(id)))).toEqual([AWAY, AWAY, AWAY]);
  store.want(at("p6"));
  await jest.advanceTimersByTimeAsync(NODE_PAUSE_MS - 1);
  expect(store.stateOf(at("p6"))).toEqual(AWAY);
  const before = sent.length;
  await jest.advanceTimersByTimeAsync(1);
  // Two at a time again.
  expect(sent.slice(before)).toEqual(["p1", "p3"]);
});

it("holds a player to the same yes and the same pause as the photos, before each piece", async () => {
  const { store, nodes, answer } = harness();
  const account = "b".repeat(32);
  const refused = jest.fn();
  const { gate, isRelayed } = store.recordingWay(account, refused);
  const { signal } = new AbortController();
  expect(await gate("hub", false, signal)).not.toBeNull();
  expect(await gate(NODE, true, signal)).toBeNull();
  expect(refused).toHaveBeenLastCalledWith({ kind: "asks", provider: NODE });
  nodes.allow(account, NODE, false);
  (await gate(NODE, true, signal))?.("failed");
  store.want(at("p1"));
  await settle();
  await answer("p1", "failed");
  (await gate(NODE, true, signal))?.("failed");
  expect(store.stateOf(at("p1"))).toEqual(AWAY);
  expect(await gate(NODE, true, signal)).toBeNull();
  expect(refused).toHaveBeenLastCalledWith(AWAY);
  // A computer that is away after a yes is no reason to go through the relay.
  expect(isRelayed(NODE)).toBe(false);
  nodes.forget(account);
  expect(await gate(NODE, true, signal)).toBeNull();
  expect(refused).toHaveBeenLastCalledWith({ kind: "asks", provider: NODE });
});

it("leaves the hub's storage its downloads however many people's computers are slow", async () => {
  const { store, nodes, sent } = harness();
  for (const n of ["1", "2", "3"]) {
    nodes.allow("b".repeat(32), n, false);
    for (const id of ["x", "y"]) store.want(at(n + id, undefined, n));
  }
  for (const id of ["h1", "h2"]) store.want(at(id, undefined, "hub"));
  await settle();
  expect(sent).toEqual(expect.arrayContaining(["h1", "h2"]));
  expect(sent).toHaveLength(6);
});

it("brings photos through the hub's relay without a question, and directly only after a yes", async () => {
  const relayed: string[] = [];
  const answers: ((read: ImageRead) => void)[] = [];
  const relay: RelayImage = ({ original }, provider) => {
    relayed.push(`${original} of ${provider}`);
    return new Promise((resolve) => answers.push(resolve));
  };
  const { store, nodes, sent, answer } = harness(undefined, relay);
  const photos = ["p1", "p2", "p3"].map((id) => at(id));
  for (const image of [...photos, at("own", OWN, "f".repeat(64))]) store.want(image);
  await settle();
  // Two at a time from one computer, also this way. The own one needs no relay.
  expect(sent).toEqual(["own"]);
  expect(relayed).toEqual([`p1 of ${NODE}`, `p2 of ${NODE}`]);
  await answer("own", "answered");
  const image = { uri: "p1", width: 1, height: 1, bytes: 1, release: () => {} };
  answers[0]?.({ kind: "shown", image, hintsFit: false });
  answers[1]?.({ kind: "failed", failure: "not_relayed" });
  await settle();
  expect(store.stateOf(at("p1")).kind).toBe("shown");
  expect(store.stateOf(at("p2"))).toEqual({ kind: "failed", failure: "not_relayed", retry: true });
  // Another post with the same photo can have another answer.
  const elsewhere = { ...at("p2"), shownBy: { id: "another", inProject: false } };
  expect(store.stateOf(elsewhere).kind).toBe("waiting");
  // Nothing goes to the computer because the relay failed.
  expect(sent).toEqual(["own"]);
  answers[2]?.({ kind: "failed", failure: "not_relayed" });
  await settle();
  expect(["b".repeat(32), OWN].map((account) => store.wayOf(account, NODE))).toEqual([
    "relay",
    null,
  ]);

  // A yes loads what the relay did not bring, and nothing that is here.
  nodes.allow("b".repeat(32), NODE, false);
  await settle();
  expect(sent).toEqual(["own", "p2", "p3"]);
  expect(store.wayOf("b".repeat(32), NODE)).toBe("direct");
  await answer("p2", "failed");
  nodes.forget("b".repeat(32));
  await settle();
  expect(relayed.slice(3)).toEqual([`p2 of ${NODE}`]);
});

it("never asks the relay for the photo of a private message, which waits for a yes", async () => {
  const relay = jest.fn<ReturnType<RelayImage>, Parameters<RelayImage>>(async () => null);
  const { store, sent } = harness(undefined, relay);
  const photo = { ...at("p1"), shownBy: null };
  store.want(photo);
  await settle();
  expect(store.stateOf(photo)).toEqual({ kind: "asks", provider: NODE });
  expect(relay).not.toHaveBeenCalled();
  expect(sent).toEqual([]);
});

it("asks as before at a hub without a relay, and asks that hub for it once", async () => {
  const relay = jest.fn<ReturnType<RelayImage>, Parameters<RelayImage>>(async () => null);
  const { store, sent } = harness(undefined, relay);
  store.want(at("p1"));
  await settle();
  store.want(at("p2"));
  await settle();
  expect(["p1", "p2"].map((id) => store.stateOf(at(id)).kind)).toEqual(["asks", "asks"]);
  expect(relay).toHaveBeenCalledTimes(1);
  expect(store.wayOf("b".repeat(32), NODE)).toBeNull();
  expect(sent).toEqual([]);
});

it("asks the hub for the preview of a photo that a computer does not bring within a second, and drops it with the photo", async () => {
  const asked: string[] = [];
  const released: string[] = [];
  const preview: ReadPreview = async ({ original }) => {
    asked.push(original);
    const uri = `preview:${original}`;
    return { uri, width: 1, height: 1, bytes: 1, release: () => released.push(uri) };
  };
  const { store, nodes, answer } = harness(undefined, undefined, preview);
  const [slow, quick, waits, hosted] = [
    at("slow"),
    at("quick"),
    at("waits", "c".repeat(32)),
    at("hosted", undefined, "hub"),
  ];
  const secret = { ...at("secret", "c".repeat(32)), shownBy: null };
  nodes.allow(slow.account, NODE, false);
  for (const image of [slow, quick, hosted, secret]) store.want(image);
  const leave = store.want(waits);
  await settle();
  await answer("quick", "answered");
  await jest.advanceTimersByTimeAsync(PREVIEW_AFTER_MS - 1);
  expect(asked).toEqual([]);
  await jest.advanceTimersByTimeAsync(1);
  // One that waits for a yes too, and never one of the hub's storage or of a private message.
  expect(asked).toEqual(["slow", "waits"]);
  expect([slow, waits].map(store.previewOf)).toEqual(["preview:slow", "preview:waits"]);
  await answer("slow", "answered");
  expect(store.previewOf(slow)).toBeNull();
  leave();
  expect(released).toEqual(["preview:slow", "preview:waits"]);
  // Back on the screen, still without a yes.
  store.want(waits);
  await jest.advanceTimersByTimeAsync(PREVIEW_AFTER_MS);
  expect(store.previewOf(waits)).toBe("preview:waits");
});
