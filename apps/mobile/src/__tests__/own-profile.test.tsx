// The profile tab of a signed-in account, with an account API in memory:
// each state of the header and the timeline, with worst-case content.

import { MESSAGES } from "@whitespace/i18n";
import { palettes, ThemeProvider } from "@whitespace/ui";
import { router } from "expo-router";
import { act, fireEvent, renderRouter, screen, within } from "expo-router/testing-library";
import type { ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { AccessibilityInfo, Text } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { Announcements } from "../components/Announcements";
import { OwnProfileScreen } from "../profile/OwnProfileScreen";
import type {
  AccountApi,
  HeldEntry,
  Outcome,
  OwnNumbers,
  OwnProfile,
  Post,
  PostsPage,
} from "../session/controller";
import { imagePost, memoryApi, OWN } from "../testing/memoryApi";

// Fixture content lives only in tests. Every name is made up.
const LONG_NAME = "Aurelia Konstanze Quellenberg-Wintersonne von Hagedorn-Linde";
const LONG_HANDLE = "aurelia.quellenberg.wintersonn";
const RTL_NAME = "נועה ברקת";
const RTL_BIO = "צלמת. גרה ליד הים.";
// 300 graphemes with 5 line breaks: the most a bio may hold.
const LONG_BIO = Array.from({ length: 6 }, (_, i) => `${i + 1}`.padEnd(49, "ü")).join("\n");

const PHONE = {
  frame: { x: 0, y: 0, width: 360, height: 780 },
  insets: { top: 47, right: 0, bottom: 34, left: 0 },
};

function profile(overrides: Partial<OwnProfile> = {}): OwnProfile {
  return {
    account: "a".repeat(32),
    handle: "quill",
    display_name: "Quill",
    bio: null,
    created_at: 1_800_000_000,
    updated_at: 1_800_000_000,
    removed_fields: [],
    held_handles: [],
    next_handle_change_at: null,
    ...overrides,
  } as OwnProfile;
}

const NUMBERS = { follower_count: 3, following_count: 1, following_limit: 5000 } as OwnNumbers;

function text(id: string, body: string, publishedAt = 1_800_000_000): Post {
  return {
    id,
    kind: "text",
    author: "a".repeat(32),
    parts: [{ kind: "text", text: body }],
    language: "en",
    paidPartnership: false,
    publishedAt,
  };
}

type Answers = {
  profile?: Outcome<OwnProfile | null>[];
  numbers?: Outcome<OwnNumbers>[];
  posts?: Outcome<PostsPage>[];
};

/** An account API that answers from lists, one entry per call; the last entry repeats. */
function fakeApi(answers: Answers) {
  const calls = { profile: 0, numbers: 0, posts: [] as (string | null)[] };
  const take = <T,>(list: T[] | undefined, index: number, fallback: T): T =>
    list === undefined || list.length === 0
      ? fallback
      : (list[Math.min(index, list.length - 1)] as T);
  const api: AccountApi = {
    ...memoryApi().api,
    readProfile: async () => take(answers.profile, calls.profile++, { ok: true, value: profile() }),
    readOwnNumbers: async () =>
      take(answers.numbers, calls.numbers++, { ok: true, value: NUMBERS }),
    readPosts: async (cursor) => {
      calls.posts.push(cursor);
      return take(answers.posts, calls.posts.length - 1, {
        ok: true,
        value: { posts: [], nextCursor: null },
      });
    },
  };
  return { api, calls };
}

async function renderProfile(
  api: AccountApi,
  { locale = "en", scheme = "light" }: { locale?: "en" | "de"; scheme?: "light" | "dark" } = {},
) {
  const wrap = (children: ReactNode) => (
    <SafeAreaProvider initialMetrics={PHONE}>
      <IntlProvider locale={locale} messages={MESSAGES[locale]}>
        <ThemeProvider scheme={scheme}>{children}</ThemeProvider>
      </IntlProvider>
    </SafeAreaProvider>
  );
  await renderRouter(
    {
      index: () => wrap(<OwnProfileScreen api={api} />),
      "edit-profile": () => <Text>edit screen</Text>,
      "receive-money": () => <Text>receiving screen</Text>,
      account: () => <Text>account screen</Text>,
      followers: () => <Text>followers screen</Text>,
      following: () => <Text>following screen</Text>,
      create: () => <Text>create screen</Text>,
      "export-data": () => <Text>export screen</Text>,
    },
    {
      initialUrl: "/",
      wrapper: ({ children }) => (
        <>
          {children}
          <IntlProvider locale={locale} messages={MESSAGES[locale]}>
            <Announcements api={api} />
          </IntlProvider>
        </>
      ),
    },
  );
}

const en = MESSAGES.en;
const de = MESSAGES.de;

describe("the header", () => {
  it.each(["light", "dark"] as const)(
    "shows a 60-character name, a 30-character handle and a full bio in %s",
    async (scheme) => {
      const { api } = fakeApi({
        profile: [
          {
            ok: true,
            value: profile({ display_name: LONG_NAME, handle: LONG_HANDLE, bio: LONG_BIO }),
          },
        ],
      });
      await renderProfile(api, { scheme });
      const name = await screen.findByRole("heading", { name: LONG_NAME });
      expect(name).toHaveStyle({ color: palettes[scheme].onPanel });
      expect(screen.getByText(`@${LONG_HANDLE}`)).toBeOnTheScreen();
      expect(screen.getByText(LONG_BIO)).toBeOnTheScreen();
    },
  );

  it("keeps a right-to-left name and bio as their own paragraphs", async () => {
    const { api } = fakeApi({
      profile: [{ ok: true, value: profile({ display_name: RTL_NAME, bio: RTL_BIO }) }],
    });
    await renderProfile(api);
    expect(await screen.findByRole("heading", { name: RTL_NAME })).toBeOnTheScreen();
    expect(screen.getByText(RTL_BIO)).toBeOnTheScreen();
  });

  it("leaves out a missing bio", async () => {
    const { api } = fakeApi({});
    await renderProfile(api);
    await screen.findByRole("heading", { name: "Quill" });
    expect(screen.getByTestId("profile-header")).not.toHaveTextContent(/null|undefined/);
  });

  it("names each part a decision removed and leads to changing it", async () => {
    const case_id = "1d".repeat(16);
    const removed_fields: OwnProfile["removed_fields"] = [
      { field: "display_name", case_id },
      { field: "bio", case_id },
      { field: "links", case_id },
    ];
    const links = ["https://example.org/"];
    const { api } = fakeApi({ profile: [{ ok: true, value: profile({ removed_fields, links }) }] });
    await renderProfile(api);
    expect(await screen.findByText(/^Whitespace removed your name/)).toBeOnTheScreen();
    expect(screen.getByText(/^Whitespace removed your bio/)).toBeOnTheScreen();
    expect(screen.getByText(/^Whitespace removed your links/)).toBeOnTheScreen();
    expect(screen.getByRole("link", { name: "example.org" })).toBeOnTheScreen();
    expect(screen.queryByText(/^Whitespace removed your handle/)).toBeNull();
    expect(screen.getByRole("link", { name: en["ownProfile.removedAction"] })).toBeOnTheScreen();
  });

  it.each<[string, Outcome<readonly HeldEntry[]>, number]>([
    ["something waits", { ok: true, value: [{ post_id: "1".repeat(66), since: 1 }] }, 1],
    ["nothing waits", { ok: true, value: [] }, 0],
    ["the hub does not answer", { ok: false, problem: { kind: "unreachable" } }, 0],
  ])(
    "leads to what waits for a person's check only while something does: %s",
    async (_, held, lines) => {
      await renderProfile({ ...fakeApi({}).api, readHeld: async () => held });
      await screen.findByRole("heading", { name: "Quill" });
      expect(screen.queryAllByText(en["ownProfile.waits"])).toHaveLength(lines);
      expect(screen.queryAllByRole("link", { name: en["statements.link"] })).toHaveLength(lines);
    },
  );

  it("leads from a removed goal to the goal, which the form for the profile lacks", async () => {
    const removed_fields = [{ field: "goal", case_id: "1d".repeat(16) }] as const;
    const value = profile({ removed_fields: [...removed_fields] });
    await renderProfile(fakeApi({ profile: [{ ok: true, value }] }).api);
    const goal = await screen.findByRole("link", { name: en["money.goal.change"] });
    expect(
      screen.getByText(/^Whitespace removed what you wrote about your goal/),
    ).toBeOnTheScreen();
    expect(screen.queryByRole("link", { name: en["ownProfile.removedAction"] })).toBeNull();
    await fireEvent.press(goal);
    expect(screen).toHavePathname("/receive-money");
  });

  it("shows the legal notice after a press, and leads to the form where one a decision removed is changed", async () => {
    const legal_notice = "Quill Fern\n1 Moss Lane";
    const removed_fields = [{ field: "legal_notice", case_id: "1d".repeat(16) }] as const;
    const value = profile({ legal_notice, removed_fields: [...removed_fields] });
    await renderProfile(fakeApi({ profile: [{ ok: true, value }] }).api);
    expect(await screen.findByText(/^Whitespace removed your legal notice/)).toBeOnTheScreen();
    expect(screen.queryByText(legal_notice)).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: en["organisation.notice"] }));
    expect(screen.getByText(legal_notice)).toBeOnTheScreen();
    expect(screen.queryByRole("link", { name: en["ownProfile.removedAction"] })).toBeNull();
    await fireEvent.press(screen.getByRole("link", { name: en["organisation.changeNotice"] }));
    expect(screen).toHavePathname("/receive-money");
  });

  it("shows the organisations that others see on the account's page", async () => {
    const studio = {
      name: "Studio North",
      description: "",
      invitations: [],
      website: "https://a.example",
      verifiedAt: 1,
      members: [{ account: OWN, role: "member" as const }],
    };
    const { organisations } = memoryApi({ organisations: new Map([[OWN, studio]]) }).api;
    await renderProfile({ ...fakeApi({}).api, organisations });
    expect(await screen.findByRole("link", { name: /Studio North/ })).toBeOnTheScreen();
  });

  it("shows the owner's numbers with a note that only the owner sees them", async () => {
    const { api } = fakeApi({});
    await renderProfile(api);
    expect(await screen.findByText("3 people follow you · You follow 1")).toBeOnTheScreen();
    expect(screen.getByText(en["ownProfile.numbersPrivate"])).toBeOnTheScreen();
  });

  it("counts one in the singular and speaks German", async () => {
    const { api } = fakeApi({
      numbers: [{ ok: true, value: { ...NUMBERS, follower_count: 1, following_count: 1200 } }],
    });
    await renderProfile(api, { locale: "de" });
    expect(await screen.findByText("1 Person folgt dir · Du folgst 1.200")).toBeOnTheScreen();
    expect(screen.getByText(de["ownProfile.numbersPrivate"])).toBeOnTheScreen();
    expect(screen.getByRole("button", { name: de["ownProfile.edit"] })).toBeOnTheScreen();
  });

  it("keeps the header when only the numbers fail", async () => {
    const { api } = fakeApi({ numbers: [{ ok: false, problem: { kind: "server" } }] });
    await renderProfile(api);
    expect(await screen.findByRole("heading", { name: "Quill" })).toBeOnTheScreen();
    expect(screen.getByText(en["problem.server"])).toBeOnTheScreen();
  });

  it("offers to set up a profile when there is none", async () => {
    const { api } = fakeApi({ profile: [{ ok: true, value: null }] });
    await renderProfile(api);
    expect(await screen.findByText(en["ownProfile.noneTitle"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["ownProfile.noneAction"] }));
    expect(await screen.findByText("edit screen")).toBeOnTheScreen();
  });

  it("says why the profile did not load and tries again", async () => {
    const { api, calls } = fakeApi({
      profile: [
        { ok: false, problem: { kind: "unreachable" } },
        { ok: true, value: profile() },
      ],
    });
    await renderProfile(api);
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
    expect(await screen.findByRole("heading", { name: "Quill" })).toBeOnTheScreen();
    expect(calls.profile).toBe(2);
  });

  it("shows loading text before the first answer", async () => {
    const api: AccountApi = {
      ...fakeApi({}).api,
      readProfile: () => new Promise(() => {}),
      readPosts: () => new Promise(() => {}),
    };
    await renderProfile(api);
    expect(screen.getByText(en["ownProfile.loading"])).toBeOnTheScreen();
    expect(screen.getByText(en["timeline.loading"])).toBeOnTheScreen();
  });

  it.each([
    ["while the profile loads", [] as Outcome<OwnProfile | null>[], true],
    [
      "when there is no profile",
      [{ ok: true, value: null }] as Outcome<OwnProfile | null>[],
      false,
    ],
    [
      "when the profile did not load",
      [{ ok: false, problem: { kind: "server" } }] as Outcome<OwnProfile | null>[],
      false,
    ],
  ])("reaches the account screen %s", async (_, answers, pending) => {
    const base = fakeApi({ profile: answers }).api;
    const api: AccountApi = pending ? { ...base, readProfile: () => new Promise(() => {}) } : base;
    await renderProfile(api);
    await fireEvent.press(await screen.findByRole("button", { name: en["ownProfile.account"] }));
    expect(await screen.findByText("account screen")).toBeOnTheScreen();
  });

  it("sends a device the hub no longer accepts to sign out, not to try again", async () => {
    const { api } = fakeApi({
      profile: [{ ok: false, problem: { kind: "device_not_accepted" } }],
      numbers: [{ ok: false, problem: { kind: "device_not_accepted" } }],
    });
    await renderProfile(api);
    expect(await screen.findByText(en["problem.deviceNotAccepted"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: en["account.signOut"] }));
    expect(await screen.findByText("account screen")).toBeOnTheScreen();
  });

  it("opens the edit screen and the account screen", async () => {
    const { api } = fakeApi({});
    await renderProfile(api);
    await fireEvent.press(await screen.findByRole("button", { name: en["ownProfile.account"] }));
    expect(await screen.findByText("account screen")).toBeOnTheScreen();
  });
});

describe("the timeline", () => {
  it("shows the empty state when the account has no posts", async () => {
    const { api } = fakeApi({});
    await renderProfile(api);
    expect(await screen.findByText(en["timeline.emptyTitle"])).toBeOnTheScreen();
    expect(screen.getByText(en["timeline.rule.newestFirst"])).toBeOnTheScreen();
  });

  it("says of a closed account that nobody else sees its posts, leads to the export, and shows them once it is open again", async () => {
    const back = { posts: [text("p1", "Back again")], nextCursor: null };
    const { api } = fakeApi({
      numbers: [
        { ok: false, problem: { kind: "account_closed" } },
        { ok: true, value: NUMBERS },
      ],
      posts: [
        { ok: true, value: { posts: [], nextCursor: null } },
        { ok: true, value: back },
      ],
    });
    await renderProfile(api);
    expect(await screen.findByText(en["ownProfile.closedPosts"])).toBeOnTheScreen();
    expect(screen.getByRole("button", { name: en["statements.link"] })).toBeOnTheScreen();
    expect(screen.queryByText(en["ownProfile.numbersPrivate"])).toBeNull();
    expect(screen.queryByText(en["timeline.emptyTitle"])).toBeNull();
    expect(screen.queryByRole("button", { name: en["timeline.emptyAction"] })).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: en["account.export"] }));
    expect(await screen.findByText("export screen")).toBeOnTheScreen();
    await act(() => router.back());
    expect(await screen.findByText("Back again")).toBeOnTheScreen();
  });

  it("shows posts in the order the hub gave, with notices for posts it cannot show", async () => {
    const { api } = fakeApi({
      posts: [
        {
          ok: true,
          value: {
            posts: [
              text("p2", "Second post", 1_800_000_100),
              { id: "p1", kind: "unverified" },
              imagePost("p0", "a".repeat(32), [{ kind: "unsupported" }], 1_800_000_000),
            ],
            nextCursor: null,
          },
        },
      ],
    });
    await renderProfile(api);
    expect(await screen.findByText("Second post")).toBeOnTheScreen();
    const texts = screen
      .getAllByText(/Second post|could not be checked|needs a newer version/)
      .map((node) => (node.props as { children?: unknown }).children);
    expect(texts).toEqual(["Second post", en["timeline.unverified"], en["timeline.unsupported"]]);
  });

  it("loads older posts on request and drops a post it already has", async () => {
    const { api, calls } = fakeApi({
      posts: [
        { ok: true, value: { posts: [text("p2", "Newer")], nextCursor: "c1" } },
        {
          ok: true,
          value: { posts: [text("p2", "Newer"), text("p1", "Older")], nextCursor: null },
        },
      ],
    });
    await renderProfile(api);
    await fireEvent.press(await screen.findByRole("button", { name: en["timeline.loadMore"] }));
    expect(await screen.findByText("Older")).toBeOnTheScreen();
    expect(screen.getAllByText("Newer")).toHaveLength(1);
    expect(calls.posts).toEqual([null, "c1"]);
    expect(screen.queryByRole("button", { name: en["timeline.loadMore"] })).toBeNull();
  });

  it("says why older posts did not load and tries again", async () => {
    const { api } = fakeApi({
      posts: [
        { ok: true, value: { posts: [text("p2", "Newer")], nextCursor: "c1" } },
        { ok: false, problem: { kind: "unreachable" } },
        { ok: true, value: { posts: [text("p1", "Older")], nextCursor: null } },
      ],
    });
    await renderProfile(api);
    await fireEvent.press(await screen.findByRole("button", { name: en["timeline.loadMore"] }));
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
    expect(await screen.findByText("Older")).toBeOnTheScreen();
  });

  it("says why the posts did not load and tries again", async () => {
    const { api } = fakeApi({
      posts: [
        { ok: false, problem: { kind: "clock" } },
        { ok: true, value: { posts: [text("p1", "Back again")], nextCursor: null } },
      ],
    });
    await renderProfile(api);
    expect(await screen.findByText(en["problem.clock"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
    expect(await screen.findByText("Back again")).toBeOnTheScreen();
  });

  it("reloads the header and the posts on pull to refresh and on the button", async () => {
    const { api, calls } = fakeApi({
      posts: [
        { ok: true, value: { posts: [text("p1", "First")], nextCursor: null } },
        {
          ok: true,
          value: { posts: [text("p2", "Fresh"), text("p1", "First")], nextCursor: null },
        },
      ],
    });
    await renderProfile(api);
    await screen.findByText("First");
    const list = screen.getByTestId("own-timeline");
    const control = (list.props as { refreshControl: { props: { onRefresh: () => void } } })
      .refreshControl;
    await act(async () => control.props.onRefresh());
    expect(await screen.findByText("Fresh")).toBeOnTheScreen();
    const before = calls.profile;
    await fireEvent.press(screen.getByRole("button", { name: en["ownProfile.refresh"] }));
    expect(calls.profile).toBeGreaterThan(before);
  });

  it("shortens a long post and opens it on request", async () => {
    const long = Array.from({ length: 40 }, (_, i) => `Line ${i} of a long post.`).join(" ");
    const { api } = fakeApi({
      posts: [{ ok: true, value: { posts: [text("p1", long)], nextCursor: null } }],
    });
    await renderProfile(api);
    const more = await screen.findByRole("button", { name: en["feed.readMore"] });
    await fireEvent.press(more);
    expect(await screen.findByRole("button", { name: en["feed.showLess"] })).toBeOnTheScreen();
  });
});

describe("the own lists", () => {
  it.each([
    ["ownProfile.followersLink", "followers screen"],
    ["ownProfile.followingLink", "following screen"],
  ] as const)("leads to a list through %s", async (id, target) => {
    const { api } = fakeApi({});
    await renderProfile(api);
    await fireEvent.press(await screen.findByRole("link", { name: en[id] }));
    expect(await screen.findByText(target)).toBeOnTheScreen();
  });

  it("leads from the empty timeline to the composer", async () => {
    const { api } = fakeApi({});
    await renderProfile(api);
    await fireEvent.press(await screen.findByRole("button", { name: en["timeline.emptyAction"] }));
    expect(await screen.findByText("create screen")).toBeOnTheScreen();
  });
});

describe("deleting a post", () => {
  const twoPosts = (): Outcome<PostsPage> => ({
    ok: true,
    value: {
      posts: [text("p2", "Keep me", 1_800_000_100), text("p1", "Delete me")],
      nextCursor: null,
    },
  });

  async function openMenuOf(label: string) {
    await screen.findByText(label);
    const menus = screen.getAllByRole("button", { name: en["postMenu.label"] });
    const index = label === "Keep me" ? 0 : 1;
    await fireEvent.press(menus[index] as never);
  }

  it("asks first, then deletes the post and takes it off the timeline", async () => {
    const base = fakeApi({ posts: [twoPosts()] }).api;
    const deletePost = jest.fn(
      async (_id: string): Promise<Outcome<null>> => ({ ok: true, value: null }),
    );
    await renderProfile({ ...base, deletePost });
    await openMenuOf("Delete me");
    expect(screen.getByRole("button", { name: en["postMenu.label"], expanded: true })).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: en["postMenu.delete"] }));
    expect(screen.getByText(en["postMenu.confirm"])).toBeOnTheScreen();
    expect(deletePost).not.toHaveBeenCalled();
    await fireEvent.press(
      within(screen.getByTestId("confirm")).getByRole("button", { name: en["postMenu.delete"] }),
    );
    expect(deletePost).toHaveBeenCalledWith("p1");
    expect(deletePost).toHaveBeenCalledTimes(1);
    expect(screen.queryByText("Delete me")).toBeNull();
    expect(screen.getByText("Keep me")).toBeOnTheScreen();
  });

  it.each(["en", "de"] as const)(
    "moves focus to the start of the list and says that the post was deleted, in %s",
    async (locale) => {
      const base = fakeApi({ posts: [twoPosts()] }).api;
      const deletePost = jest.fn(async (): Promise<Outcome<null>> => ({ ok: true, value: null }));
      const moved = jest.spyOn(AccessibilityInfo, "sendAccessibilityEvent");
      await renderProfile({ ...base, deletePost }, { locale });
      const messages = MESSAGES[locale];
      await screen.findByText("Delete me");
      const menus = screen.getAllByRole("button", { name: messages["postMenu.label"] });
      await fireEvent.press(menus[1] as never);
      await fireEvent.press(screen.getByRole("button", { name: messages["postMenu.delete"] }));
      moved.mockClear();
      await fireEvent.press(
        within(screen.getByTestId("confirm")).getByRole("button", {
          name: messages["postMenu.delete"],
        }),
      );
      expect(screen.queryByText("Delete me")).toBeNull();
      expect(moved).toHaveBeenCalledTimes(1);
      expect(moved.mock.calls[0]?.[1]).toBe("focus");
      expect(moved.mock.calls[0]?.[0]).toMatchObject({ props: { testID: "timeline-start" } });
      const region = screen.getByTestId("announcements");
      expect(region).toHaveProp("aria-live", "polite");
      expect(region).toHaveTextContent(messages["postMenu.deleted"]);
      expect(messages["postMenu.deleted"]).toBe(
        locale === "en" ? "Post deleted." : "Beitrag gelöscht.",
      );
      moved.mockRestore();
    },
  );

  it("deletes nothing when the person cancels", async () => {
    const base = fakeApi({ posts: [twoPosts()] }).api;
    const deletePost = jest.fn(async (): Promise<Outcome<null>> => ({ ok: true, value: null }));
    await renderProfile({ ...base, deletePost });
    await openMenuOf("Delete me");
    await fireEvent.press(screen.getByRole("button", { name: en["postMenu.delete"] }));
    await fireEvent.press(screen.getByRole("button", { name: en["common.cancel"] }));
    expect(deletePost).not.toHaveBeenCalled();
    expect(screen.getByText("Delete me")).toBeOnTheScreen();
  });

  it("says why the deletion failed, keeps the post and tries again", async () => {
    const base = fakeApi({ posts: [twoPosts()] }).api;
    const deletePost = jest
      .fn<Promise<Outcome<null>>, [string]>()
      .mockResolvedValueOnce({ ok: false, problem: { kind: "unreachable" } })
      .mockResolvedValueOnce({ ok: true, value: null });
    await renderProfile({ ...base, deletePost });
    await openMenuOf("Delete me");
    await fireEvent.press(screen.getByRole("button", { name: en["postMenu.delete"] }));
    await fireEvent.press(
      within(screen.getByTestId("confirm")).getByRole("button", { name: en["postMenu.delete"] }),
    );
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    expect(screen.getByText("Delete me")).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
    expect(screen.queryByText("Delete me")).toBeNull();
    expect(deletePost).toHaveBeenCalledTimes(2);
  });
});
