// The highlights of a person: the row on their page and on the own profile,
// what the page of one says, and taking an own one off.

import { MESSAGES } from "@whitespace/i18n";
import { Stack, useLocalSearchParams } from "expo-router";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { CommentsScreen } from "../comments/CommentsScreen";
import { OwnProfileScreen } from "../profile/OwnProfileScreen";
import type { AccountApi } from "../session/controller";
import {
  imagePost,
  memoryApi,
  OWN,
  photo,
  profileOf,
  refused,
  textPost,
  videoOf,
} from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const B = "b".repeat(32);
const AT = Date.UTC(2026, 11, 23, 12) / 1000;
const FOG = `01${"12".repeat(32)}`;
const highlight = true as const;

function PostPage({ api }: { api: AccountApi }) {
  const { post = "" } = useLocalSearchParams<{ post: string }>();
  return <CommentsScreen api={api} post={post} />;
}

/** A post, a highlight with a photo and one of text alone, by `author`. */
const byAuthor = (author: string) => [
  { ...imagePost("hill", author, [photo("c1", 9 / 16, "A hill."), "Up here."], AT), highlight },
  { ...textPost(FOG, author, "Fog over the harbour.", AT), highlight },
  textPost("post", author, "An ordinary post.", AT),
];

function open(author: string, path: string) {
  const memory = memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [B, profileOf(B, "noa", "Noa Reed")],
    ]),
    posts: new Map([[author, byAuthor(author)]]),
  });
  const { api } = memory;
  const routes = {
    _layout: () => <Stack screenOptions={{ headerShown: false }} />,
    profile: () => <OwnProfileScreen api={api} />,
    "post-comments/[post]": () => <PostPage api={api} />,
  };
  return { ...memory, shown: () => renderScreens(api, routes, path) };
}

const names = () => within(screen.getByTestId("highlights")).getAllByRole("link");

it("stand in a row of their own, and lead to a page that says what they are", async () => {
  const { shown } = open(B, "/u/noa");
  await shown();
  await screen.findByTestId("highlights");
  const [hill, fog, ...others] = names();
  expect(hill).toHaveAccessibleName("“A hill.”, highlight of Dec 23, 2026");
  expect(fog).toHaveAccessibleName("“Fog over the harbour.”, highlight of Dec 23, 2026");
  expect(others).toEqual([]);
  // Not a second time among the posts.
  expect(await screen.findByText("An ordinary post.")).toBeOnTheScreen();
  expect(screen.getAllByText("Fog over the harbour.")).toHaveLength(1);

  await fireEvent.press(screen.getByRole("link", { name: /^“Fog over/ }));
  expect(await screen.findByTestId("highlight-notice")).toHaveTextContent(en["highlights.page"]);
  expect(screen.queryByRole("button", { name: en["highlights.menu"] })).toBeNull();
});

it("shows a video by its poster, and says that it is one", async () => {
  const memory = open(B, "/u/noa");
  const recording = videoOf("v1", "The tide.");
  const tide = imagePost("tide", B, [{ kind: "recording", recording }, "Up here."], AT);
  memory.queue("readHighlights", { ok: true, value: [tide] });
  await memory.shown();
  await screen.findByTestId("highlights");
  expect(names()).toHaveLength(1);
  expect(names()[0]).toHaveAccessibleName("“The tide.”, highlight with a video of Dec 23, 2026");
  // Whoever looks reads the same word.
  expect(names()[0]).toHaveTextContent(en["highlights.video"]);
  await waitFor(() => expect(memory.requests).toContain("GET /v1/objects/poster-v1"));
  expect(within(screen.getByTestId("highlights")).queryByRole("button")).toBeNull();
});

it("leave the page of an account while the reader blocks it", async () => {
  const { shown } = open(B, "/u/noa");
  await shown();
  await screen.findByTestId("highlights");
  await fireEvent.press(await screen.findByRole("button", { name: en["accountPage.more"] }));
  await fireEvent.press(await screen.findByRole("button", { name: /^Block/ }));
  await fireEvent.press(
    within(await screen.findByTestId("confirm")).getByRole("button", { name: /^Block/ }),
  );
  await waitFor(() => expect(screen.queryByTestId("highlights")).toBeNull());
});

it("shows six at first and the others on a press", async () => {
  const memory = open(B, "/u/noa");
  const many = Array.from({ length: 8 }, (_, i) => textPost(`h${i}`, B, `Day ${i}`, AT));
  memory.queue("readHighlights", { ok: true, value: many });
  await memory.shown();
  await screen.findByTestId("highlights");
  expect(names()).toHaveLength(6);
  await fireEvent.press(screen.getByRole("button", { name: en["highlights.more"] }));
  await waitFor(() => expect(names()).toHaveLength(8));
  expect(screen.queryByRole("button", { name: en["highlights.more"] })).toBeNull();
});

it("says that they could not be read, and tries again", async () => {
  const memory = open(OWN, "/profile");
  memory.queue("readHighlights", refused({ kind: "unreachable" }));
  await memory.shown();
  await fireEvent.press(await screen.findByRole("button", { name: en["common.tryAgain"] }));
  expect(await screen.findByTestId("highlights")).toBeOnTheScreen();
});

it("takes an own one off after a question, back to the profile without it", async () => {
  const memory = open(OWN, "/profile");
  await memory.shown();
  await fireEvent.press(await screen.findByRole("link", { name: /^“Fog over/ }));
  expect(await screen.findByTestId("highlight-notice")).toHaveTextContent(en["highlights.pageOwn"]);
  await fireEvent.press(screen.getByRole("button", { name: en["highlights.menu"] }));
  await fireEvent.press(await screen.findByRole("button", { name: en["highlights.takeOff"] }));
  const question = within(await screen.findByTestId("confirm"));
  expect(memory.requests).not.toContain(`DELETE /posts/${FOG}`);
  await fireEvent.press(question.getByRole("button", { name: en["highlights.takeOff"] }));
  await waitFor(() => expect(screen).toHavePathname("/profile"));
  expect(memory.requests).toContain(`DELETE /posts/${FOG}`);
  expect(names()).toHaveLength(1);
  expect(await screen.findByText(en["highlights.takenOff"])).toBeOnTheScreen();
});
