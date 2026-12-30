// What an organisation published, where people read it: under its name, with
// the way to its page and from there to its stories.

import { MESSAGES } from "@whitespace/i18n";
import { router } from "expo-router";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { AccessibilityInfo } from "react-native";
import StoriesRoute from "../app/account-stories/[account]";
import HiddenCommentsRoute from "../app/hidden-comments/[post]";
import LikersRoute from "../app/likes/[post]";
import CommentsRoute from "../app/post-comments/[post]";
import PublishedByRoute from "../app/published-by/[content]";
import StoryLikersRoute from "../app/story-likes/[story]";
import { FeedScreen } from "../feed/FeedScreen";
import { OrganisationPosts } from "../organisations/OrganisationPosts";
import { PublicPageScreen } from "../organisations/PublicPageScreen";
import type { AccountApi } from "../session/controller";
import { StoriesScreen } from "../stories/StoriesScreen";
import { comment } from "../testing/comments";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, profileOf, textPost } from "../testing/memoryApi";
import type { StoredOrganisation } from "../testing/memoryPages";
import { renderScreens } from "../testing/screens";
import type { VoiceApi } from "../voice/api";

jest.mock("../members/offered", () => ({ PLACES_OFFERED: true, VOICES_OFFERED: true }));
let mockApi: AccountApi;
jest.mock("../session/SessionProvider", () => ({
  useAccountApi: () => mockApi,
  useReaderApi: () => mockApi,
}));

const en = MESSAGES.en;
const NORTH = "a1".repeat(16);
const GONE = "a2".repeat(16);
const SILENT = "a4".repeat(16);
const MIRA = "b1".repeat(16);
const POST = `01${"1".repeat(64)}`;
const STORY = `01${"5".repeat(64)}`;
const NOW = 1_800_000_000;

/** Studio North with its `members`, and an account that has neither a profile nor a public page. */
const hub = (members: StoredOrganisation["members"] = []) =>
  memoryApi({
    publishers: new Map([
      [POST, MIRA],
      [STORY, null],
    ]),
    profiles: new Map([[MIRA, profileOf(MIRA, "mira", "Mira")]]),
    likes: new Map([[POST, [GONE, "a3".repeat(16)]]]),
    storyLikes: new Map([[STORY, [GONE]]]),
    comments: new Map([[POST, [comment("k1", MIRA, "Is there a ramp?")]]]),
    views: new Map([
      [POST, 31],
      [STORY, 9],
    ]),
    following: [NORTH, GONE],
    posts: new Map([
      [NORTH, [textPost(POST, NORTH, "Doors open at eight", 2)]],
      [GONE, [textPost("2".repeat(64), GONE, "The last one", 1)]],
    ]),
    organisations: new Map([
      [
        NORTH,
        {
          name: "Studio North",
          description: "Prints and paper.",
          invitations: [],
          members,
          legalNotice: { entity: "Mira North", address: "1 Quay Street", contact: "421 555" },
          website: "https://studio.north.example",
          verifiedAt: 1,
        },
      ],
    ]),
    stories: new Map([
      [
        NORTH,
        [
          {
            id: STORY,
            account: NORTH,
            content: { kind: "text" as const, text: "The ink is dry." },
            language: "en",
            cameBackAt: null,
            paidPartnership: false,
            mentioned: null,
            publishedAt: NOW - 60,
            expiresAt: NOW + 86_340,
          },
        ],
      ],
    ]),
    time: NOW,
  });

it("leads from a post under its name in the feed to its page, and from there to its stories", async () => {
  const { api, requests } = hub();
  await renderScreens(api, {
    index: () => <FeedScreen api={api} />,
    "organisation-page/[organisation]": () => <PublicPageScreen api={api} id={NORTH} />,
    "account-stories/[account]": () => <StoriesScreen api={api} account={NORTH} />,
    "report/organisation/[organisation]": () => null,
  });
  await screen.findByText("Doors open at eight");
  // The other author has neither a profile nor a page.
  expect(screen.getByText(en["feed.unnamed"])).toBeOnTheScreen();
  // The signed read of the page would tell the hub who reads its posts.
  expect(requests).not.toContain(`GET /organisations/${NORTH}`);
  const name = en["people.openPage"]
    .replace("{name}", inSentence("Studio North"))
    .replace("{what}", en["people.organisation"]);
  await fireEvent.press(screen.getByRole("link", { name }));
  expect(await screen.findByText("Prints and paper.")).toBeOnTheScreen();
  // A build that does not offer working together asks nothing about it either.
  expect(requests.join()).not.toContain("/collaborations/");
  await fireEvent.press(await screen.findByRole("link", { name: en["stories.open"] }));
  expect(await screen.findByRole("heading", { name: "Studio North" })).toBeOnTheScreen();
  expect(screen.getByText("The ink is dry.")).toBeOnTheScreen();
});

it("leads a follower from the feed to the question about a new main key, and shows its posts after a yes", async () => {
  const { api: base } = hub();
  const code = "01234 56789 01234 56789 01234 56789";
  let agreed = false;
  let looked = false;
  let answers = false;
  // Without the new main key the device cannot check the posts.
  const checked =
    <A extends unknown[]>(read: (...args: A) => ReturnType<AccountApi["readPagePosts"]>) =>
    async (...args: A) => {
      const page = await read(...args);
      // Only then does the device know of the question.
      looked = true;
      if (!page.ok || agreed) return page;
      const posts = page.value.posts.map(({ id }) => ({ id, kind: "unverified" }) as const);
      return { ...page, value: { ...page.value, posts } };
    };
  const agree = jest.fn<ReturnType<VoiceApi["agree"]>, [string, string]>(async () => {
    agreed = true;
    return { ok: true, value: true };
  });
  const api = {
    ...base,
    organisations: {
      ...base.organisations,
      readFound: async (id: string) =>
        id === SILENT
          ? ({ ok: false, problem: { kind: "unreachable" } } as const)
          : base.organisations.readFound(id),
    },
    readFeed: checked(base.readFeed),
    readPagePosts: checked(base.readPagePosts),
    voice: {
      ...base.voice,
      readOpenQuestions: async () =>
        ({ ok: true, value: looked && !agreed ? [GONE, NORTH, SILENT] : [] }) as const,
      readReplaced: async () => {
        if (!answers) return { ok: false, problem: { kind: "unreachable" } } as const;
        const asked = agreed ? null : { code, declined: false, replacedAt: NOW };
        return { ok: true, value: { asked, last: { code, at: NOW } } } as const;
      },
      agree,
    },
  };
  await renderScreens(api, {
    index: () => <FeedScreen api={api} />,
    "organisation-page/[organisation]": () => <PublicPageScreen api={api} id={NORTH} />,
  });
  const from = inSentence("Studio North");
  const words = (id: keyof typeof en) => en[id].replaceAll("{from}", from);
  // One whose page is gone has nowhere to ask, and one that did not answer still may.
  const panels = await screen.findAllByTestId("main-key-open");
  expect(panels).toHaveLength(2);
  expect(panels[1]).toHaveTextContent(en["mainKey.openUnnamed"], { exact: false });
  expect(screen.getByText(words("mainKey.open"))).toBeOnTheScreen();
  const [toNorth] = screen.getAllByRole("link", { name: en["mainKey.openPage"] });
  if (toNorth === undefined) throw new Error("no way to the page");
  await fireEvent.press(toNorth);
  // A look that failed does not pass for an organisation that replaced nothing.
  expect(await screen.findByText(words("mainKey.notLooked"))).toBeOnTheScreen();
  answers = true;
  await press(en["common.tryAgain"]);
  const question = within(await screen.findByTestId("main-key-question"));
  expect(question.getByText(code)).toBeOnTheScreen();
  expect(
    question.getByText("https://studio.north.example/.well-known/whitespace-root-key.txt"),
  ).toBeOnTheScreen();
  expect(await screen.findByText(en["timeline.unverified"])).toBeOnTheScreen();
  expect(screen.queryByTestId("main-key-replaced")).toBeNull();

  await press(en["mainKey.sameCode"]);
  expect(await screen.findByText("Doors open at eight")).toBeOnTheScreen();
  expect(agree).toHaveBeenCalledWith(NORTH, code);
  // From then on it says when, and lets the person compare again.
  const replaced = within(await screen.findByTestId("main-key-replaced"));
  expect(replaced.getByText(/gives January 15, 2027 as the date/)).toBeOnTheScreen();
  expect(replaced.queryByText(code)).toBeNull();
  await press(en["organisation.showCode"]);
  expect(replaced.getByText(code)).toBeOnTheScreen();

  await act(async () => router.back());
  expect(await screen.findByText("Doors open at eight")).toBeOnTheScreen();
  expect(screen.queryByTestId("main-key-open")).toBeNull();
});

const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const openMenu = async (api: AccountApi) => {
  mockApi = api;
  await renderScreens(api, {
    index: () => <PublicPageScreen api={api} id={NORTH} />,
    "likes/[post]": LikersRoute,
    "account-stories/[account]": StoriesRoute,
    "published-by/[content]": PublishedByRoute,
    "story-likes/[story]": StoryLikersRoute,
    "post-comments/[post]": CommentsRoute,
    "hidden-comments/[post]": HiddenCommentsRoute,
  });
  await fireEvent.press(await screen.findByRole("button", { name: en["postMenu.label"] }));
  return screen.queryByRole("link", { name: en["likers.howMany"] });
};

it("tells its members how many like a post in its voice, and not who", async () => {
  const { api } = hub([{ account: OWN, role: "member" }]);
  const link = await openMenu(api);
  if (link === null) throw new Error("no way to the number");
  await fireEvent.press(link);
  expect(await screen.findByText("2 people like this post.")).toBeOnTheScreen();
  expect(screen.getByText(en["likers.forMembers"])).toBeOnTheScreen();
  expect(screen.queryByText(en["views.forEditors"])).toBeNull();
});

it("tells an editor how many like a story in its voice, and how often it and a post were viewed, one press away", async () => {
  const { api, requests } = hub([{ account: OWN, role: "editor" }]);
  await openMenu(api);
  await fireEvent.press(screen.getByRole("link", { name: en["likers.open"] }));
  expect(await screen.findByText("31 views.")).toBeOnTheScreen();
  expect(screen.getByText(en["views.forEditors"])).toBeOnTheScreen();
  await act(async () => router.back());
  await fireEvent.press(await screen.findByRole("link", { name: en["stories.open"] }));
  const link = await screen.findByRole("link", { name: en["storyLikers.voiceTitle"] });
  // The viewer reads unsigned: a signed read beside it would name the reader.
  const numbers = /^GET \/(stories\/views|social\/story-likes\/)/;
  expect(requests.filter((request) => numbers.test(request))).toEqual([]);
  await fireEvent.press(link);
  expect(await screen.findByText("9 views.")).toBeOnTheScreen();
  expect(screen.getByText("1 person likes this story.")).toBeOnTheScreen();
  expect(screen.getByText(en["storyLikers.forMembers"])).toBeOnTheScreen();
  expect(screen.getByText(en["views.forEditors"])).toBeOnTheScreen();
});

it("lets an editor delete a post in its voice, whoever published it", async () => {
  const { api, requests } = hub([{ account: OWN, role: "editor" }]);
  await openMenu(api);
  await press(en["postMenu.delete"]);
  await press(en["postMenu.delete"]);
  await waitFor(() => expect(screen.queryByText("Doors open at eight")).toBeNull());
  expect(requests).toContain(`DELETE /posts/${POST}?organisation=${NORTH}`);
});

it("lists all its posts for its members, says who sees each, and lets an editor delete one", async () => {
  const { api, requests, world } = hub([{ account: OWN, role: "editor" }]);
  const everywhere = { organisation: null, project: null, onTimeline: true };
  const inside = textPost("3".repeat(66), NORTH, "Keys are at the desk", 1);
  world.posts.set(NORTH, [
    { ...textPost(POST, NORTH, "Doors open at eight", 2), places: everywhere, readers: "everyone" },
    { ...inside, places: everywhere, readers: "author" },
  ]);
  await renderScreens(api, {
    index: () => <OrganisationPosts api={api} organisation={NORTH} />,
    "post-comments/[post]": () => null,
  });
  expect(await screen.findByText("Keys are at the desk")).toBeOnTheScreen();
  expect(screen.getAllByText(en["places.voiceNowhere"])).toHaveLength(1);
  // The hub serves the comments only of the one that everyone reads.
  expect(screen.getAllByRole("link", { name: en["comments.open"] })).toHaveLength(1);
  const [menu] = screen.getAllByRole("button", { name: en["postMenu.label"] });
  if (menu === undefined) throw new Error("no menu");
  await fireEvent.press(menu);
  await press(en["postMenu.delete"]);
  await press(en["postMenu.delete"]);
  await waitFor(() => expect(screen.queryByText("Doors open at eight")).toBeNull());
  expect(requests).toEqual([
    `GET /organisations/${NORTH}`,
    `GET /posts/own?organisation=${NORTH}`,
    `DELETE /posts/${POST}?organisation=${NORTH}`,
  ]);
});

it("lets an editor manage the topic and the comments of a post in its voice, on the way from its page", async () => {
  const { api, requests } = hub([{ account: OWN, role: "editor" }]);
  await openMenu(api);
  await fireEvent.press(await screen.findByRole("link", { name: en["comments.open"] }));
  const named = (id: "comments.hideName" | "comments.pinName" | "comments.showAgainName") =>
    en[id].replace("{name}", inSentence("Mira"));
  expect(await screen.findByText(en["comments.asYourself"])).toBeOnTheScreen();
  await press(en["topic.change"]);
  await press(en["topic.music"]);
  await press(named("comments.pinName"));
  await screen.findByText(en["comments.pinned"]);
  await press(named("comments.hideName"));
  expect(screen.getByText(en["comments.hideForVoice"])).toBeOnTheScreen();
  await press(en["comments.hide"]);
  await waitFor(() => expect(screen.queryByText("Is there a ramp?")).toBeNull());
  const spoken = jest
    .spyOn(AccessibilityInfo, "announceForAccessibilityWithOptions")
    .mockImplementation();
  await press(en["comments.fromVoiceFollowers"]);
  const now = en["comments.nowVoiceFollowers"];
  await waitFor(() => expect(spoken).toHaveBeenCalledWith(now, { queue: true }));
  spoken.mockRestore();
  await fireEvent.press(screen.getByTestId("comments-from-nobody"));
  await screen.findByTestId("closed-notice");
  await fireEvent.press(screen.getByTestId("hidden-comments-link"));
  await press(named("comments.showAgainName"));
  await screen.findByText(en["comments.hiddenEmptyTitle"]);
  const acted = requests.filter((request) => request.includes(`?organisation=${NORTH}`));
  expect(acted).toEqual([
    `PUT /posts/${POST}/topic?organisation=${NORTH} music`,
    `PUT /comments/k1/pinned?organisation=${NORTH}`,
    `PUT /comments/k1/hidden?organisation=${NORTH}`,
    `PUT /comments/by-post/${POST}/closed?organisation=${NORTH}&except=followers`,
    `PUT /comments/by-post/${POST}/closed?organisation=${NORTH}`,
    `GET /comments/by-post/${POST}/hidden?organisation=${NORTH}`,
    `DELETE /comments/k1/hidden?organisation=${NORTH}`,
  ]);
});

it("offers nothing on the comments when the address names an organisation that did not write the post", async () => {
  mockApi = hub([{ account: OWN, role: "editor" }]).api;
  await renderScreens(
    mockApi,
    { index: () => null, "post-comments/[post]": CommentsRoute },
    `/post-comments/${POST}?organisation=${GONE}`,
  );
  await screen.findByText("Is there a ramp?");
  expect(screen.queryByTestId("comments-from")).toBeNull();
  expect(screen.queryByText(en["comments.asYourself"])).toBeNull();
});

it("offers a member below editor nothing on the comments", async () => {
  const { api, world } = hub([{ account: OWN, role: "member" }]);
  world.commentsFrom.set(POST, "followers");
  await openMenu(api);
  await fireEvent.press(await screen.findByRole("link", { name: en["comments.open"] }));
  await screen.findByText("Is there a ramp?");
  // The hub takes a member's comment without a follow, so the words name them.
  expect(screen.getByText(en["comments.voiceFollowersOnly"])).toBeOnTheScreen();
  expect(screen.queryByTestId("comments-from")).toBeNull();
  expect(screen.queryByText(en["comments.hide"])).toBeNull();
});

it("lets an editor delete its story, on the way from its page", async () => {
  const { api, requests } = hub([{ account: OWN, role: "editor" }]);
  await openMenu(api);
  await fireEvent.press(await screen.findByRole("link", { name: en["stories.open"] }));
  await press(en["stories.delete"]);
  await press(en["stories.delete"]);
  await waitFor(() => expect(requests).toContain(`DELETE /stories/${STORY}?organisation=${NORTH}`));
});

it("offers a member below editor no deletion", async () => {
  await openMenu(hub([{ account: OWN, role: "member" }]).api);
  expect(screen.queryByRole("button", { name: en["postMenu.delete"] })).toBeNull();
  await fireEvent.press(await screen.findByRole("link", { name: en["stories.open"] }));
  expect(await screen.findByText("The ink is dry.")).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["stories.delete"] })).toBeNull();
  expect(screen.queryByRole("link", { name: en["storyLikers.voiceTitle"] })).toBeNull();
});

it("tells an admin who published a post and a story in its voice", async () => {
  const { api, requests } = hub([{ account: OWN, role: "admin" }]);
  await openMenu(api);
  await fireEvent.press(screen.getByRole("link", { name: en["publishedBy.title"] }));
  expect(await screen.findByText("Mira")).toBeOnTheScreen();
  expect(screen.getByText(en["publishedBy.whom"])).toBeOnTheScreen();
  await act(async () => router.back());
  await fireEvent.press(await screen.findByRole("link", { name: en["stories.open"] }));
  await fireEvent.press(await screen.findByRole("button", { name: en["stories.more"] }));
  await fireEvent.press(screen.getByRole("link", { name: en["publishedBy.title"] }));
  expect(await screen.findByText(en["publishedBy.deleted"])).toBeOnTheScreen();
  expect(requests.at(-1)).toBe(`GET /stories/${STORY}/publisher?organisation=${NORTH}`);
});

it("offers an editor deletion, and not who published", async () => {
  await openMenu(hub([{ account: OWN, role: "editor" }]).api);
  expect(screen.queryByRole("link", { name: en["publishedBy.title"] })).toBeNull();
  await fireEvent.press(await screen.findByRole("link", { name: en["stories.open"] }));
  expect(await screen.findByRole("button", { name: en["stories.delete"] })).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["stories.more"] }));
  expect(screen.queryByRole("link", { name: en["publishedBy.title"] })).toBeNull();
});

it("shows nobody else the way to that number", async () => {
  expect(await openMenu(hub().api)).toBeNull();
  expect(within(screen.getByTestId("post-menu")).getAllByRole("link")).toHaveLength(1);
});

it("says that nothing is there for an account with neither a profile nor a page", async () => {
  const { api } = hub();
  await renderScreens(api, { index: () => <StoriesScreen api={api} account={GONE} /> });
  expect(await screen.findByText(en["stories.missing"])).toBeOnTheScreen();
});
