// Where a reader is told that an account got a new key by email, and that no
// screen shows what an account signed without that
// (docs/protocol/directory.md, section 8.8).

import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { MESSAGES } from "@whitespace/i18n";
import { Stack } from "expo-router";
import { fireEvent, screen, within } from "expo-router/testing-library";
import { StoriesScreen } from "../stories/StoriesScreen";
import { C, comment, P, renderComments, world } from "../testing/comments";
import { memoryApi, textPost } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const B = "b".repeat(32);
/** 3 March 2027, at noon. */
const CAME_BACK = Date.UTC(2027, 2, 3, 12) / 1000;
const LINE = "New key by email on Mar 3, 2027";
const IN_FULL =
  "This account got a new key by email on March 3, 2027. Whitespace cannot prove that it is the same person.";

it("says it in full on the account's page, also of one that did it meanwhile, and beside each post there", async () => {
  const memory = memoryApi(world());
  await renderScreens(memory.api, {}, "/u/aurelia");
  await screen.findByText("Morning light on the harbour.");
  expect(screen.queryByTestId("came-back-page")).toBeNull();
  expect(screen.queryByTestId("came-back")).toBeNull();

  memory.world.cameBack.set(B, CAME_BACK);
  const post = { ...textPost(P, B, "Back again.", 1_800_000_300), cameBackAt: CAME_BACK };
  memory.world.posts.set(B, [post]);
  memory.requests.length = 0;
  await fireEvent.press(screen.getByRole("button", { name: en["accountPage.refresh"] }));
  expect(await screen.findByText(IN_FULL)).toBeOnTheScreen();
  await screen.findByText("Back again.");
  // The posts are checked with the root key that this read takes.
  const rootKey = memory.requests.indexOf(`GET /directory/accounts/${B}/root-key`);
  expect(rootKey).toBeGreaterThan(-1);
  expect(memory.requests.indexOf(`GET /posts/by-account/${B}`)).toBeGreaterThan(rootKey);
  expect(screen.getByText(LINE)).toBeOnTheScreen();
  // It would lead to the page it stands on.
  expect(screen.queryByRole("link", { name: LINE })).toBeNull();
});

it.each([
  ["a post", 0, "/u/aurelia"],
  ["a comment", 1, "/u/noa"],
])("leads from the line beside %s to the page of who wrote it", async (_, at, page) => {
  const memory = memoryApi({
    ...world(),
    posts: new Map([[B, [{ ...textPost(P, B, "Light.", 1), cameBackAt: CAME_BACK }]]]),
    comments: new Map([
      [P, [{ ...comment("k1", C, "Mine."), cameBackAt: CAME_BACK }, comment("k2", B, "Mine too.")]],
    ]),
  });
  await renderComments(memory);
  await screen.findByText("Mine too.");
  const lines = screen.getAllByRole("link", { name: LINE });
  expect(lines).toHaveLength(2);
  await fireEvent.press(lines[at] as (typeof lines)[number]);
  expect(screen).toHavePathname(page);
});

it("says it above a story, in its name and when it comes up, beside that it is advertising", async () => {
  const story = (id: string, text: string) => ({
    ...{ id, account: B, content: { kind: "text" as const, text }, language: "en" },
    ...{ paidPartnership: true, cameBackAt: CAME_BACK, mentioned: null },
    ...{ publishedAt: 1_800_000_000, expiresAt: 1_800_086_400 },
  });
  const stories = new Map([[B, [story("s1", "Fog."), story("s2", "Sun.")]]]);
  const memory = memoryApi({ ...world(), stories, time: 1_800_000_060 });
  await renderScreens(memory.api, {
    _layout: () => <Stack />,
    index: () => <StoriesScreen api={memory.api} account={B} />,
  });
  await screen.findByText("Fog.");
  await fireEvent.press(screen.getByRole("button", { name: en["stories.next"] }));
  const said = `${en["advertising.label"]}. ${LINE}`;
  expect(screen.getByLabelText(new RegExp(`^${said}, `))).toBeOnTheScreen();
  expect(screen.getByTestId("announcements")).toHaveTextContent(new RegExp(`^${said}\\.`));
  expect(within(screen.getByTestId("story")).queryByText(LINE)).toBeNull();
  await fireEvent.press(screen.getByRole("link", { name: LINE }));
  expect(screen).toHavePathname("/u/aurelia");
});

/** The types of what somebody signed, as the session hands it out. */
const SIGNED =
  /\b(?:Post|PostComment|Story|StoryContent|FeedEntry|Verified(?:Post|Comment|Story))\b/;
/** What draws the line, or makes what `Timeline` draws with it. */
const DRAWS = /\b(?:postItem|useEntryItems|useCommentRows|cameBackLine|marksOf)\(|<StoryFrame\b/;
/** The screens that name one of these types and show nothing of it that needs the line. */
const WITHOUT: Record<string, string> = {
  "areas/AreaScreen.tsx": "hands its read to the list of posts",
  "collaborations/Figures.tsx": "the own posts",
  "compose/VoiceChoice.tsx": "the own posts",
  "highlights/HighlightRow.tsx": "stands on the author's page, which says it in full",
  "messages/ConversationScreen.tsx": "hands the stories to its lines",
  "messages/lines.tsx": "a conversation asks before it lets a new device in",
  "places/PlacesLine.tsx": "where an own post shows",
  "places/PostPlacesScreen.tsx": "where an own post shows",
  "stories/StoriesLink.tsx": "whether there are stories, and nothing of them",
  "topics/TopicScreen.tsx": "hands its read to the list of posts",
};

/** The reads of the account API whose answer holds such content. */
function readsOf(controller: string): RegExp {
  const pages = "PostsPage|CommentsPage|AccountStories|Post|PostComment";
  const read = new RegExp(`^  (\\w+)\\([^;]*?\\): Promise<Outcome<[^;]*\\b(?:${pages})\\b`, "gm");
  const names = [...controller.matchAll(read)].map(([, name]) => name);
  expect(names).toEqual(
    expect.arrayContaining(["readPosts", "readPostsOf", "readPost", "readComments", "readStories"]),
  );
  return new RegExp(`\\.(?:${names.join("|")})\\(`);
}

it("no screen shows what an account signed and leaves the line out", () => {
  const src = join(__dirname, "..");
  const reads = readsOf(readFileSync(join(src, "session/controller.ts"), "utf8"));
  const found = readdirSync(src, { recursive: true, encoding: "utf8" })
    .filter((file) => file.endsWith(".tsx") && !/^(?:__tests__|testing)\//.test(file))
    .filter((file) => {
      const text = readFileSync(join(src, file), "utf8").replace(/\/\*[\s\S]*?\*\/|\/\/.*$/gm, "");
      return (SIGNED.test(text) || reads.test(text)) && !DRAWS.test(text);
    });
  expect(found.sort()).toEqual(Object.keys(WITHOUT).sort());
});

it("no page acts on the terms of a collaboration and leaves out that a signer got a new key", () => {
  const folder = join(__dirname, "../collaborations");
  const pages = readdirSync(folder)
    .filter((file) => file.endsWith(".tsx"))
    .map((file) => readFileSync(join(folder, file), "utf8"))
    .filter((text) => /\breadParts\(api\b/.test(text));
  expect(pages.length).toBeGreaterThan(0);
  for (const page of pages) expect(page).toContain("<SignersCameBack");
});
