// Blocking an account and lifting the block: the control on the page, the
// confirmation, the page after a block, the page after an unblock, failures,
// block_limit_reached, and the blocked accounts list with its paging, its
// unblock and its empty state.

import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, within } from "expo-router/testing-library";
import { BlockedList } from "../people/BlockedList";
import { PeopleList } from "../people/PeopleList";
import { storesFor } from "../state/accountStores";
import { BlockStore } from "../state/blocks";
import { inSentence, LONG_HANDLE, LONG_NAME, RTL_NAME } from "../testing/fixtures";
import { deferred, memoryApi, OWN, profileOf, refused, type World } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const de = MESSAGES.de;
const B = "b".repeat(32);
const C = "c".repeat(32);
const NORTH = "d".repeat(32);

function world(): Partial<World> {
  return {
    profiles: new Map([
      [B, profileOf(B, LONG_HANDLE, LONG_NAME)],
      [C, profileOf(C, "noa", RTL_NAME)],
      [OWN, profileOf(OWN, "quill", "Quill")],
    ]),
    following: [C],
  };
}

async function openPage(memory: ReturnType<typeof memoryApi>, path: string) {
  await renderScreens(memory.api, {}, path);
}

const blockButton = () => screen.findByRole("button", { name: en["block.block"] });
const unblockButton = () => screen.findByRole("button", { name: en["block.unblock"] });
const followControl = () => screen.queryByTestId("follow-control");

describe("the block control on another account's page", () => {
  it("asks before blocking, and cancelling keeps the state", async () => {
    await openPage(memoryApi(world()), "/u/noa");
    await fireEvent.press(await blockButton());
    const confirm = screen.getByTestId("confirm");
    expect(within(confirm).getByText(new RegExp(`@${inSentence("noa")}`))).toBeOnTheScreen();
    await fireEvent.press(within(confirm).getByRole("button", { name: en["common.cancel"] }));
    expect(await blockButton()).toBeOnTheScreen();
  });

  it("confirms the block: the follow control hides and Unblock shows", async () => {
    const memory = memoryApi({ ...world(), following: [C] });
    await openPage(memory, "/u/noa");
    // Before the block, the follow control is there.
    expect(await screen.findByRole("button", { name: en["follow.unfollow"] })).toBeOnTheScreen();
    await fireEvent.press(await blockButton());
    const confirm = screen.getByTestId("confirm");
    await fireEvent.press(within(confirm).getByRole("button", { name: en["block.block"] }));
    expect(await unblockButton()).toBeOnTheScreen();
    // The follow control is gone.
    expect(followControl()).toBeNull();
    // The hub got the block.
    expect(memory.world.blocked).toContain(C);
    // The follow ended.
    expect(memory.world.following).not.toContain(C);
  });

  it("unblocks without asking: the follow control returns in its not-following state", async () => {
    const memory = memoryApi({ ...world(), blocked: [C], following: [] });
    await openPage(memory, "/u/noa");
    await unblockButton();
    expect(followControl()).toBeNull();
    await fireEvent.press(await unblockButton());
    expect(await blockButton()).toBeOnTheScreen();
    expect(await screen.findByRole("button", { name: en["follow.follow"] })).toBeOnTheScreen();
    expect(memory.world.blocked).not.toContain(C);
  });

  it("disables the button while the request runs and takes no second press", async () => {
    const memory = memoryApi({ ...world(), blocked: [C] });
    const answer = deferred<{ ok: true; value: null }>();
    memory.queue("setBlock", answer.promise);
    await openPage(memory, "/u/noa");
    await fireEvent.press(await unblockButton());
    const busy = screen.getByRole("button", { name: en["block.unblocking"] });
    expect(busy).toBeDisabled();
    await fireEvent.press(busy);
    answer.resolve({ ok: true, value: null });
    expect(await blockButton()).toBeOnTheScreen();
    expect(memory.count("DELETE /social/blocks/")).toBe(1);
  });

  it("shows block_limit_reached with its own sentence", async () => {
    const memory = memoryApi(world());
    memory.queue("setBlock", refused({ kind: "block_limit" }));
    await openPage(memory, "/u/noa");
    await fireEvent.press(await blockButton());
    const confirm = screen.getByTestId("confirm");
    await fireEvent.press(within(confirm).getByRole("button", { name: en["block.block"] }));
    expect(await screen.findByText(en["problem.blockLimit"])).toBeOnTheScreen();
    expect(await blockButton()).toBeOnTheScreen();
  });

  it("shows a failure and keeps the state as the hub last told it", async () => {
    const memory = memoryApi(world());
    memory.queue("setBlock", refused({ kind: "unreachable" }));
    await openPage(memory, "/u/noa");
    await fireEvent.press(await blockButton());
    const confirm = screen.getByTestId("confirm");
    await fireEvent.press(within(confirm).getByRole("button", { name: en["block.block"] }));
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    expect(await blockButton()).toBeOnTheScreen();
    expect(memory.world.blocked).not.toContain(C);
  });

  it("shows Try again when the block read fails", async () => {
    const memory = memoryApi(world());
    memory.queue("readBlock", { ok: false, problem: { kind: "unreachable" } });
    await openPage(memory, "/u/noa");
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    const retry = screen.getByRole("button", { name: en["common.tryAgain"] });
    await fireEvent.press(retry);
    expect(await blockButton()).toBeOnTheScreen();
  });

  it("announces the block and the unblock", async () => {
    const memory = memoryApi({ ...world(), following: [C] });
    await openPage(memory, "/u/noa");
    await fireEvent.press(await blockButton());
    const confirm = screen.getByTestId("confirm");
    await fireEvent.press(within(confirm).getByRole("button", { name: en["block.block"] }));
    await unblockButton();
    const announcements = screen.getByTestId("announcements");
    expect(
      within(announcements).getByText(`You blocked ${inSentence(RTL_NAME)}.`),
    ).toBeOnTheScreen();
    await fireEvent.press(await unblockButton());
    await blockButton();
    expect(
      within(announcements).getByText(`You unblocked ${inSentence(RTL_NAME)}.`),
    ).toBeOnTheScreen();
  });
});

describe("the blocked accounts list", () => {
  function blockedWorld(): Partial<World> {
    return {
      ...world(),
      blocked: [B, C],
    };
  }

  async function openList(memory: ReturnType<typeof memoryApi>) {
    await renderScreens(
      memory.api,
      { "blocked-accounts": () => <BlockedList api={memory.api} /> },
      "/blocked-accounts",
    );
  }

  it("shows each blocked account with its name and handle, and an Unblock button", async () => {
    const memory = memoryApi(blockedWorld());
    await openList(memory);
    expect(await screen.findByRole("heading", { name: en["block.listTitle"] })).toBeOnTheScreen();
    expect(screen.getByText(LONG_NAME)).toBeOnTheScreen();
    expect(screen.getByText(RTL_NAME)).toBeOnTheScreen();
    const buttons = screen.getAllByRole("button", { name: en["block.unblock"] });
    expect(buttons).toHaveLength(2);
  });

  it("unblocks from the list: the row leaves, and an open page of the account learns it", async () => {
    const memory = memoryApi(blockedWorld());
    await openList(memory);
    await screen.findByText(LONG_NAME);
    // What a page of the account, open behind the list, watches.
    const { blockStore } = storesFor(memory.api);
    const unwatch = blockStore.watch(B);
    await act(async () => {});
    expect(blockStore.get(B)).toMatchObject({ kind: "ready", on: true });
    const buttons = screen.getAllByRole("button", { name: en["block.unblock"] });
    await fireEvent.press(buttons[0] as never);
    expect(screen.queryByText(LONG_NAME)).toBeNull();
    expect(screen.getByText(RTL_NAME)).toBeOnTheScreen();
    expect(memory.world.blocked).toEqual([C]);
    expect(blockStore.get(B)).toMatchObject({ kind: "ready", on: false });
    unwatch();
  });

  it("shows no failure on a row while a page's unblock of the same account is out", async () => {
    const memory = memoryApi(blockedWorld());
    await openList(memory);
    await screen.findByText(LONG_NAME);
    const sent = deferred<{ ok: true; value: null }>();
    memory.queue("setBlock", sent.promise);
    const fromPage = storesFor(memory.api).blockStore.change(C, false);
    const rowOfC = () => screen.getAllByRole("button", { name: en["block.unblock"] }).at(-1);
    await fireEvent.press(rowOfC() as never);
    // The row sent nothing, so it shows no refusal and can be pressed again.
    expect(screen.queryByText(en["problem.refused"])).toBeNull();
    expect(rowOfC()).toBeEnabled();
    expect(memory.count("DELETE /social/blocks/")).toBe(1);
    await act(async () => {
      sent.resolve({ ok: true, value: null });
      await fromPage;
    });
    expect(screen.queryByText(RTL_NAME)).toBeNull();
  });

  it("pages through the list", async () => {
    const E = "e".repeat(32);
    const F = "f".repeat(32);
    const G = "00".repeat(16);
    const profiles = new Map([
      [B, profileOf(B, LONG_HANDLE, LONG_NAME)],
      [C, profileOf(C, "noa", RTL_NAME)],
      [E, profileOf(E, "eve", "Eve")],
      [F, profileOf(F, "fay", "Fay")],
      [G, profileOf(G, "gem", "Gem")],
    ]);
    const memory = memoryApi({ profiles, blocked: [B, C, E, F, G] }, { pageSize: 2 });
    await openList(memory);
    expect(await screen.findByText(LONG_NAME)).toBeOnTheScreen();
    expect(screen.getByText(RTL_NAME)).toBeOnTheScreen();
    expect(screen.queryByText("Eve")).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: en["people.loadMore"] }));
    expect(await screen.findByText("Eve")).toBeOnTheScreen();
  });

  it("shows the empty state", async () => {
    const memory = memoryApi(world());
    await openList(memory);
    expect(await screen.findByText(en["block.emptyTitle"])).toBeOnTheScreen();
    expect(screen.getByText(en["block.emptyBody"])).toBeOnTheScreen();
  });

  it("speaks German", async () => {
    const memory = memoryApi(world());
    await renderScreens(
      memory.api,
      { "blocked-accounts": () => <BlockedList api={memory.api} /> },
      "/blocked-accounts",
      { locale: "de" },
    );
    expect(await screen.findByRole("heading", { name: de["block.listTitle"] })).toBeOnTheScreen();
    expect(screen.getByText(de["block.emptyTitle"])).toBeOnTheScreen();
  });
});

describe("a block drops the account from what shows followed accounts", () => {
  it("the story row drops it, also from the answer of a read that runs", async () => {
    const memory = memoryApi({ ...world(), following: [B, C] });
    const { blockStore, storyRow } = storesFor(memory.api);
    const row = [B, C].map((account) => ({ account, newestStoryId: account }));
    const names = () => storyRow.getSnapshot().shown.map((entry) => entry.account);
    memory.queue("readStoryRow", { ok: true, value: row });
    await storyRow.read();
    expect(names()).toEqual([B, C]);
    const slow = deferred<{ ok: true; value: typeof row }>();
    memory.queue("readStoryRow", slow.promise);
    const reading = storyRow.read();
    await blockStore.change(C, true);
    expect(names()).toEqual([B]);
    slow.resolve({ ok: true, value: row });
    await reading;
    expect(names()).toEqual([B]);
  });

  it("the followers list drops the blocked account", async () => {
    const memory = memoryApi({ ...world(), followers: [C] });
    const { blockStore } = storesFor(memory.api);
    await renderScreens(
      memory.api,
      { followers: () => <PeopleList api={memory.api} list="followers" /> },
      "/followers",
    );
    expect(await screen.findByText(RTL_NAME)).toBeOnTheScreen();
    await act(async () => {
      await blockStore.change(C, true);
    });
    expect(screen.queryByText(RTL_NAME)).toBeNull();
  });
});

describe("the follow store after a block", () => {
  it("ended() drops a read and a change that were out, and keeps nothing of a closed page", async () => {
    const memory = memoryApi(world());
    const { followStore } = storesFor(memory.api);
    const changes: [string, boolean][] = [];
    followStore.onChange((account, on) => changes.push([account, on]));
    const settle = async () => {
      // Enough microtask hops for the store's awaits to run.
      for (let i = 0; i < 5; i++) await Promise.resolve();
    };
    const read = deferred<{ ok: true; value: boolean }>();
    memory.queue("readFollow", read.promise);
    const unwatch = followStore.watch(C);
    followStore.ended(C);
    read.resolve({ ok: true, value: true });
    await settle();
    expect(followStore.get(C)).toMatchObject({ kind: "ready", on: false });

    // A follow that was out when the block came.
    const follow = deferred<{ ok: true; value: null }>();
    memory.queue("setFollow", follow.promise);
    void followStore.change(C, true);
    followStore.ended(C);
    follow.resolve({ ok: true, value: null });
    await settle();
    expect(followStore.get(C)).toMatchObject({ kind: "ready", on: false, busy: false });
    expect(changes).not.toContainEqual([C, true]);

    // The same after the page closed: the next page reads the hub again.
    const late = deferred<{ ok: true; value: null }>();
    memory.queue("setFollow", late.promise);
    void followStore.change(C, true);
    unwatch();
    followStore.ended(C);
    late.resolve({ ok: true, value: null });
    await settle();
    const again = followStore.watch(C);
    expect(followStore.get(C)).toEqual({ kind: "loading" });
    again();
  });
});

describe("the block store", () => {
  it("takes one change at a time for an account no page watches, and a page opened meanwhile ends with what the hub took", async () => {
    const memory = memoryApi({ ...world(), blocked: [C] });
    const { blockStore } = storesFor(memory.api);
    const sent = deferred<{ ok: true; value: null }>();
    memory.queue("setBlock", sent.promise);
    const first = blockStore.change(C, false);
    expect(await blockStore.change(C, false)).toEqual({ ok: false, problem: null });
    // A page of the account opens while the change is out; its read is older than the change.
    const read = deferred<{ ok: true; value: boolean }>();
    memory.queue("readBlock", read.promise);
    const unwatch = blockStore.watch(C);
    sent.resolve({ ok: true, value: null });
    expect(await first).toEqual({ ok: true });
    read.resolve({ ok: true, value: true });
    for (let i = 0; i < 5; i++) await Promise.resolve();
    expect(blockStore.get(C)).toEqual({ kind: "ready", on: false, busy: false, problem: null });
    unwatch();
  });

  it("reads the blocked accounts with the feed, no unsigned list beside them, and a block made meanwhile counts", async () => {
    const memory = memoryApi(world());
    const { blockStore, feed } = storesFor(memory.api);
    const list = deferred<{ ok: true; value: { accounts: string[]; nextCursor: null } }>();
    memory.queue("readBlocks", list.promise);
    await feed.load();
    const unsigned = jest.fn(
      async () => ({ ok: true, value: { items: [B, C], nextCursor: null } }) as const,
    );
    const read = blockStore.leaveOut((account: string) => account, unsigned);
    const page = read(null);
    await blockStore.change(C, true);
    expect(unsigned).not.toHaveBeenCalled();
    list.resolve({ ok: true, value: { accounts: [], nextCursor: null } });
    expect(await page).toMatchObject({ value: { items: [B] } });
    // Reading beside an unsigned list would tell the hub who reads it.
    await read(null);
    expect(memory.count("GET /social/blocks")).toBe(1);
  });

  it("leaves out an account whose page says it is blocked, as another device did", async () => {
    const memory = memoryApi(world());
    const { blockStore } = storesFor(memory.api);
    await blockStore.readAll();
    const told: unknown[] = [];
    blockStore.onChange((account, on) => told.push([account, on]));
    memory.world.blocked = [C];
    blockStore.watch(C);
    for (let i = 0; i < 5; i++) await Promise.resolve();
    expect(told).toEqual([[C, true]]);
    const read = blockStore.leaveOut(
      (account: string) => account,
      async () => ({ ok: true, value: { items: [B, C], nextCursor: null } }),
    );
    expect(await read(null)).toMatchObject({ value: { items: [B] } });
  });

  it("gives up on a hub whose pages never end", async () => {
    const api = {
      ...memoryApi(world()).api,
      readBlocks: async () => ({ ok: true, value: { accounts: [], nextCursor: "1" } }) as const,
    };
    expect(await new BlockStore(api).readAll()).toEqual({ kind: "server" });
  });

  it("takes a change while the account's read is still out", async () => {
    const memory = memoryApi(world());
    const { blockStore } = storesFor(memory.api);
    memory.queue("readBlock", deferred<{ ok: true; value: boolean }>().promise);
    const unwatch = blockStore.watch(C);
    expect(await blockStore.change(C, true)).toEqual({ ok: true });
    expect(memory.world.blocked).toContain(C);
    expect(blockStore.get(C)).toMatchObject({ kind: "ready", on: true });
    unwatch();
  });
});

describe("the blocks of an organisation", () => {
  const acting = `?organisation=${NORTH}`;

  it("takes an account by its handle, lists it, and lets it go, without touching the own blocks", async () => {
    const memory = memoryApi(world());
    const { requests } = memory;
    const blocks = () => requests.filter((request) => request.includes("/social/blocks/"));
    await renderScreens(memory.api, {
      index: () => <BlockedList api={memory.api} organisation={NORTH} />,
    });
    expect(await screen.findByText(en["block.voiceEmpty"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["block.voiceBlock"] }));
    const form = screen.getByTestId("block-form");
    await fireEvent.changeText(screen.getByTestId("block-handle"), "nobody");
    await fireEvent.press(within(form).getByRole("button", { name: en["block.block"] }));
    expect(await screen.findByText(en["organisations.error.unknownHandle"])).toBeOnTheScreen();
    expect(blocks()).toEqual([]);
    await fireEvent.changeText(screen.getByTestId("block-handle"), " @Noa");
    await fireEvent.press(within(form).getByRole("button", { name: en["block.block"] }));
    await fireEvent.press(await unblockButton());
    expect(await screen.findByText(en["block.voiceEmpty"])).toBeOnTheScreen();
    expect(blocks()).toEqual([
      `PUT /social/blocks/${C}${acting}`,
      `DELETE /social/blocks/${C}${acting}`,
    ]);
    expect(requests).not.toContain("GET /social/blocks");
    expect(memory.world.following).toEqual([C]);
  });

  it("says why it failed, also when the person is no admin any more", async () => {
    const memory = memoryApi(world());
    const lost = refused({ kind: "voice", why: "blocks" });
    await renderScreens(memory.api, {
      index: () => <BlockedList api={memory.api} organisation={NORTH} />,
    });
    await fireEvent.press(await screen.findByRole("button", { name: en["block.voiceBlock"] }));
    await fireEvent.changeText(screen.getByTestId("block-handle"), "noa");
    memory.queue("setBlock", lost);
    await fireEvent.press(await blockButton());
    expect(await screen.findByText(en["compose.error.voice.blocks"])).toBeOnTheScreen();
  });
});
