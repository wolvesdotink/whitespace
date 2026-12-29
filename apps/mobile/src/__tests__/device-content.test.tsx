// What a blocked device published: the way to the list, what stands in it,
// and that each entry can be deleted, also one the app cannot show, but none
// that the device did not sign.

import { fromHex, namesSigner, toBase64Url } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, within } from "expo-router/testing-library";
import { DevicesScreen } from "../devices/DevicesScreen";
import type { Device } from "../devices/devices";
import { PublishedScreen } from "../devices/PublishedScreen";
import {
  type DeviceEntries,
  type DeviceEntry,
  type PublishedKind,
  readPublished,
} from "../devices/published";
import type { Role } from "../organisations/api";
import type { AccountApi, Post } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { memoryApi, OWN } from "../testing/memoryApi";
import type { StoredOrganisation } from "../testing/memoryPages";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const AT = 1_800_000_000;
const THEIRS = "d".repeat(64);

const device = (id: string, more: Partial<Device> = {}): Device => ({
  id,
  own: false,
  signedInAt: AT,
  newUntil: null,
  pausedUntil: null,
  endedAt: null,
  ...more,
});
const entry = (id: string, more: Partial<DeviceEntry> = {}): DeviceEntry => ({
  id,
  text: `Words of ${id}`,
  at: AT,
  href: "/profile",
  ...more,
});

it("the way to the list stands at a device that is blocked or ended, and at no other", async () => {
  const devices = [
    device("own", { own: true }),
    device("acts"),
    device("blocked", { pausedUntil: AT + 9 }),
    device("ended", { endedAt: AT }),
  ];
  const { api } = memoryApi({ devices });
  await renderScreens(api, { index: () => <DevicesScreen api={api} /> });
  await screen.findAllByTestId("device");
  const leads = screen
    .getAllByTestId("device")
    .map((panel) => within(panel).queryByRole("link", { name: en["devices.published.title"] }));
  expect(leads.map((link) => link !== null)).toEqual([false, false, true, true]);
});

const NONE = { items: [], nextCursor: null };

/** The API of an account whose device published `lists`, one for each read of a kind. */
const publishing = (
  memory: ReturnType<typeof memoryApi>,
  lists: Partial<Record<PublishedKind, DeviceEntries[]>>,
): AccountApi => ({
  ...memory.api,
  readPublished: async (device, kind) => {
    expect(device).toBe(THEIRS);
    return { ok: true, value: lists[kind]?.shift() ?? NONE };
  },
});

it.each([
  ["posts", "DELETE /posts/x", "postMenu"],
  ["comments", "DELETE /comments/x", "commentMenu"],
  ["stories", "DELETE /stories/x", null],
] as const)(
  "one of the %s is deleted after a question, though the app cannot show it",
  async (kind, request, menu) => {
    const memory = memoryApi({ devices: [device(THEIRS, { endedAt: AT })] });
    const unknown = entry("x", { text: null, at: null, href: null });
    // Only the stories are read again: the hub names 50 of them and no next page.
    const lists = {
      [kind]: [
        { ...NONE, items: [unknown, entry("y")] },
        { ...NONE, items: [entry("z")] },
      ],
    };
    const api = publishing(memory, lists);
    await renderScreens(api, { index: () => <PublishedScreen api={api} device={THEIRS} /> });
    const [panel] = await screen.findAllByTestId("published");
    if (panel === undefined) throw new Error("no entry");
    expect(within(panel).getByText(en["devices.published.unknown"])).toBeOnTheScreen();
    expect(within(panel).queryByRole("link")).toBeNull();
    const press = () => fireEvent.press(within(panel).getByRole("button", { name: /^Delete/ }));
    await press();
    expect(
      screen.getByText(menu === null ? en["stories.deleteConfirm"] : en[`${menu}.confirm`]),
    ).toBeOnTheScreen();
    expect(memory.requests).not.toContain(request);
    await press();
    expect(await screen.findByText(`Words of ${kind === "stories" ? "z" : "y"}`)).toBeOnTheScreen();
    expect(screen.getAllByTestId("published")).toHaveLength(1);
    expect(memory.requests).toContain(request);
    expect(
      screen.getByText(menu === null ? en["stories.deleted"] : en[`${menu}.deleted`]),
    ).toBeOnTheScreen();
  },
);

it("the page names the organisations the person writes for, and says instead of an empty list that some stories are missing", async () => {
  const page = (name: string, role: Role): StoredOrganisation => ({
    ...{ name, description: "", invitations: [] },
    members: [{ account: OWN, role, hidden: false }],
  });
  const memory = memoryApi({
    organisations: new Map([
      ["1".repeat(32), page("Studio North", "editor")],
      ["2".repeat(32), page("Studio South", "member")],
    ]),
  });
  const api = publishing(memory, { stories: [{ ...NONE, meta: { failed: true } }] });
  await storesFor(api).organisations.load();
  await renderScreens(api, { index: () => <PublishedScreen api={api} device={THEIRS} /> });
  expect(await screen.findByText(en["devices.published.failedStories"])).toBeOnTheScreen();
  expect(screen.queryByText(en["devices.published.noStories"])).toBeNull();
  expect(screen.getByText(en["devices.published.noPosts"])).toBeOnTheScreen();
  // This build offers no messages.
  expect(screen.queryByText(en["devices.published.messages"])).toBeNull();
  expect(screen.getByRole("link", { name: /Studio North/ })).toBeOnTheScreen();
  expect(screen.queryByRole("link", { name: /Studio South/ })).toBeNull();
});

describe("what the hub lists", () => {
  /** Reads `kind` from the place "here", of a hub that lists `posts`, each signed by the key beside it. */
  const read = (
    kind: PublishedKind,
    parts: { posts?: [Post, string][]; comments?: object; stories?: object },
  ) => {
    const { posts = [] } = parts;
    const asked = { account: OWN, device: THEIRS };
    const listed = posts.map(([{ id }, signer]) => ({
      post_id: id,
      post: toBase64Url(fromHex(`${"00".repeat(6)}${signer}`)),
    }));
    return readPublished({
      hub: {
        get: async (path: string, { query }: { query: object }) => {
          expect([path, query]).toEqual(["/posts/own", { device: THEIRS, cursor: "here" }]);
          return { ok: true, data: { posts: listed, next_cursor: "more" } };
        },
      } as never,
      core: {
        namesSigner,
        readOwnComments: async (options: object) => {
          expect(options).toMatchObject({ ...asked, cursor: "here" });
          return parts.comments;
        },
        readDeviceStories: async (options: object) => {
          expect(options).toMatchObject(asked);
          return parts.stories;
        },
      } as never,
      crypto: {} as never,
      account: OWN,
      viewer: async () => ({}) as never,
      verifyOwn: async (page) => {
        const ids = page.posts.map(({ post_id: id }) => id);
        const value = posts.map(([post]) => post).filter(({ id }) => ids.includes(id));
        return { ok: true, value };
      },
    })(THEIRS, kind, "here");
  };
  const post = (id: string, more: Partial<Extract<Post, { kind: "text" }>> = {}): Post => ({
    id,
    kind: "text",
    author: OWN,
    parts: [{ kind: "text", text: "Hello." }],
    language: null,
    cameBackAt: null,
    paidPartnership: false,
    publishedAt: AT,
    ...more,
  });

  it("of posts leads to where each stands, without one of another device or one that did not verify", async () => {
    const places = { organisation: null, project: null, onTimeline: false };
    const posts: [Post, string][] = [
      [post("open"), THEIRS],
      [post("hidden", { places, readers: "author" }), THEIRS],
      [post("new", { parts: [{ kind: "unsupported" }] }), THEIRS],
    ];
    const listed = await read("posts", { posts });
    expect(listed).toEqual({
      ok: true,
      value: {
        items: [
          {
            id: "open",
            text: "Hello.",
            at: AT,
            href: { pathname: "/post-comments/[post]", params: { post: "open", author: OWN } },
          },
          {
            id: "hidden",
            text: "Hello.",
            at: AT,
            href: { pathname: "/post-pages/[post]", params: { post: "hidden" } },
          },
          expect.objectContaining({ id: "new", text: null }),
        ],
        nextCursor: "more",
      },
    });
    const value = listed.ok ? listed.value : NONE;
    const wrong: [Post, string][] = [
      [post("own"), "e".repeat(64)],
      [{ id: "bad", kind: "unverified" }, THEIRS],
    ];
    for (const one of wrong) {
      expect(await read("posts", { posts: [...posts, one] })).toEqual({
        ok: true,
        value: { ...value, meta: { failed: true } },
      });
    }
  });

  it("of comments keeps what others do not see, and says when some did not verify", async () => {
    const comment = { commentIdText: "c", postIdText: "p", text: "Held." };
    const comments = {
      ok: true,
      comments: [{ comment, state: "held", receivedAt: AT }],
      failed: 1,
      failedIds: ["bad"],
      nextCursor: null,
    };
    const href = { pathname: "/post-comments/[post]", params: { post: "p", comment: "c" } };
    expect(await read("comments", { comments })).toEqual({
      ok: true,
      value: {
        items: [{ id: "c", text: "Held.", at: AT, href, state: "held" }],
        nextCursor: null,
        meta: { failed: true },
      },
    });
  });

  it("of stories leads into the project that one is in, and says when some did not verify", async () => {
    const story = (id: string) => ({
      storyIdText: id,
      publishedAt: AT,
      content: { kind: "text", text: "Now." },
      words: null,
    });
    const stories = {
      ok: true,
      stories: [
        { story: story("a"), project: null },
        { story: story("b"), project: "p" },
      ],
      failed: 1,
      delisted: 0,
      unsupported: ["new"],
    };
    const pathname = "/account-stories/[account]";
    const listed = await read("stories", { stories });
    expect(listed).toEqual({
      ok: true,
      value: {
        items: [
          { id: "a", text: "Now.", at: AT, href: { pathname, params: { account: OWN } } },
          {
            id: "b",
            text: "Now.",
            at: AT,
            href: { pathname, params: { account: "p", of: "project" } },
          },
          { id: "new", text: null, at: null, href: null },
        ],
        nextCursor: null,
        meta: { failed: true },
      },
    });
    // One whose media was taken off is no story that could not be checked.
    const off = await read("stories", { stories: { ...stories, failed: 0, delisted: 1 } });
    expect(off.ok && off.value.meta).toBeUndefined();
  });
});
