// What a post is about, where people read it: the topics in Explore, the
// posts of one, and the topic under a post, which its author can change.
// The composer's choice is in compose.test.tsx.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import TopicRoute from "../app/topic/[topic]";
import { ExploreScreen } from "../explore/ExploreScreen";
import type { AccountApi } from "../session/controller";
import { B, C, D, OWN_POST, P, press, renderComments, world } from "../testing/comments";
import { memoryApi, OWN, refused, textPost } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";
import type { Topic } from "../topics/topics";

let mockApi: AccountApi;
jest.mock("../session/SessionProvider", () => ({ useAccountApi: () => mockApi }));

const en = MESSAGES.en;

const about = (n: number, author: string, topic: Topic) => ({
  ...textPost(`01${"0".repeat(63)}${n}`, author, `Words ${n}`, 1_800_000_000 + n),
  topic,
});

const open = (api: AccountApi, url: string, locale: "en" | "de" = "en") => {
  mockApi = api;
  const index = () => <ExploreScreen api={api} />;
  return renderScreens(api, { index, "topic/[topic]": TopicRoute }, url, { locale });
};

it.each(["en", "de"] as const)(
  "leads from Explore to the posts of a topic, newest first, and names none of them to the hub (%s)",
  async (locale) => {
    const m = MESSAGES[locale];
    const posts = new Map([
      [B, [about(4, B, "music"), about(3, B, "food"), about(1, B, "music")]],
      [C, [about(2, C, "music")]],
      [D, [about(5, D, "music")]],
    ]);
    const { api, requests } = memoryApi({ ...world(), posts, blocked: [D] });
    await open(api, "/", locale);
    await screen.findByText("Words 3");
    expect(screen.getByText(m["explore.rule"])).toBeOnTheScreen();
    expect(within(screen.getByTestId("explore-topics")).getAllByRole("link")).toHaveLength(12);
    const before = requests.length;
    await fireEvent.press(screen.getByRole("link", { name: m["topic.music"] }));
    expect(await screen.findByRole("heading", { name: m["topic.music"] })).toBeOnTheScreen();
    await screen.findByText("Words 1");
    expect(screen.getByText(m["topic.rule"])).toBeOnTheScreen();
    const shown = within(screen.getByTestId("topic")).getAllByText(/^Words/);
    for (const [at, words] of ["Words 4", "Words 2", "Words 1"].entries()) {
      expect(shown[at]).toHaveTextContent(words);
    }
    expect(requests.slice(before)).toContain("GET /posts/by-topic/music");
    expect(requests.slice(before).filter((r) => !r.startsWith("GET /posts/by-topic"))).toEqual(
      [B, C].map((account) => `GET /profiles/by-account/${account}`),
    );
    expect(screen.queryByTestId("like-control")).toBeNull();
  },
);

it("says that no post has the topic, and that there is no page for a word that is none", async () => {
  await open(memoryApi().api, "/topic/travel");
  expect(await screen.findByText(en["topic.empty"])).toBeOnTheScreen();
  await screen.unmount();
  await open(memoryApi().api, "/topic/gossip");
  expect(await screen.findByText(en["notFound.body"])).toBeOnTheScreen();
});

const link = (name: "topic.music" | "topic.film") =>
  screen.queryByRole("link", { name: en["topic.is"].replace("{topic}", en[name]) });

it("shows the topic under a post as a link, which only its author can change", async () => {
  const memory = memoryApi(world());
  memory.world.posts.set(B, [{ ...textPost(P, B, "Harbour", 1), topic: "music" }]);
  await renderComments(memory, P);
  await screen.findByText("Harbour");
  expect(screen.queryByTestId("post-topic")).toBeNull();
  const music = link("topic.music");
  if (music === null) throw new Error("no link");
  await fireEvent.press(music);
  expect(screen).toHavePathname("/topic/music");
  await screen.unmount();

  await renderComments(memory, OWN_POST, OWN);
  expect(await screen.findByText(en["topic.unset"])).toBeOnTheScreen();
  await press(en["topic.change"]);
  await press(en["topic.film"]);
  await waitFor(() => expect(link("topic.film")).toBeOnTheScreen());
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["topic.changed"]);
  await press(en["topic.change"]);
  await press(en["topic.none"]);
  await waitFor(() => expect(link("topic.film")).toBeNull());
  expect(memory.requests.filter((request) => request.includes("/topic"))).toEqual([
    `PUT /posts/${OWN_POST}/topic film`,
    `PUT /posts/${OWN_POST}/topic null`,
  ]);
});

it("says why the topic did not change, and shows the one the hub holds", async () => {
  const memory = memoryApi(world());
  memory.queue("setTopic", refused({ kind: "unreachable" }));
  await renderComments(memory, OWN_POST, OWN);
  await screen.findByText(en["topic.unset"]);
  // The hub took the change whose answer was lost.
  memory.world.posts.set(OWN, [{ ...textPost(OWN_POST, OWN, "Mine", 1), topic: "music" }]);
  await press(en["topic.change"]);
  await press(en["topic.music"]);
  expect(await screen.findByTestId("change-failed")).toHaveTextContent(
    `${en["problem.unreachable"]}${en["common.tryAgain"]}`,
  );
  await waitFor(() => expect(link("topic.music")).toBeOnTheScreen());
});
