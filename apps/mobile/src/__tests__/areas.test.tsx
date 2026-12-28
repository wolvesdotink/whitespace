// Which place a post is about, where people read it: the places from Explore,
// the posts of one, and the place under a post.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import PlaceRoute from "../app/place/[area]";
import CountryRoute from "../app/places/[country]";
import PlacesRoute from "../app/places/index";
import { ExploreScreen } from "../explore/ExploreScreen";
import type { AccountApi } from "../session/controller";
import { B, C, OWN_POST, P, renderComments, world } from "../testing/comments";
import { AREAS, memoryApi, OWN, refused, textPost } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

let mockApi: AccountApi;
jest.mock("../session/SessionProvider", () => ({ useAccountApi: () => mockApi }));

const en = MESSAGES.en;

const areaOf = (id: string) => {
  const area = AREAS.areas.find((one) => one.id === id);
  if (area === undefined) throw new Error(`no place ${id}`);
  return area;
};
const about = (n: number, author: string, id: string) => ({
  ...textPost(`01${"0".repeat(63)}${n}`, author, `Words ${n}`, 1_800_000_000 + n),
  area: areaOf(id),
});

const open = (api: AccountApi, url: string) => {
  mockApi = api;
  const index = () => <ExploreScreen api={api} />;
  const screens = {
    index,
    "places/index": PlacesRoute,
    "places/[country]": CountryRoute,
    "place/[area]": PlaceRoute,
  };
  return renderScreens(api, screens, url);
};
const link = (name: string) => screen.getByRole("link", { name });
const names = (testID: string) =>
  within(screen.getByTestId(testID))
    .getAllByRole("link")
    .map((one) => one.props["accessibilityLabel"] ?? one.props["aria-label"]);

it("leads from Explore over a country to the posts about a place and what is inside it, and reads the list once", async () => {
  const posts = new Map([
    [B, [about(3, B, "q2079"), about(1, B, "de-sn")]],
    [C, [about(2, C, "de-by")]],
  ]);
  const { api, requests } = memoryApi({ ...world(), posts });
  await open(api, "/");
  await screen.findByText("Words 3");
  const before = requests.length;
  await fireEvent.press(link(en["area.title"]));
  await screen.findByRole("heading", { name: en["area.withPosts"] });
  expect(names("areas-with-posts")).toEqual(["Germany"]);
  expect(names("areas-rest")).toEqual(["Japan", "Switzerland"]);
  await fireEvent.press(link("Germany"));
  await screen.findByRole("heading", { name: "Places in Germany" });
  expect(names("areas-with-posts")).toEqual(["Leipzig", "Saxony"]);
  expect(names("areas-rest")).toEqual(["Bavaria", "Munich"]);
  await fireEvent.press(link("Saxony"));
  await screen.findByText("Words 1");
  expect(screen.getByRole("heading", { name: "Saxony, Germany" })).toBeOnTheScreen();
  expect(screen.getByText(en["area.rule"])).toBeOnTheScreen();
  const shown = within(screen.getByTestId("area")).getAllByText(/^Words/);
  expect(shown.map((one) => one.props["children"])).toEqual(["Words 3", "Words 1"]);
  // No like and no view names what a person reads about.
  expect(screen.queryByTestId("like-control")).toBeNull();
  expect(requests.slice(before)).toEqual([
    "GET /posts/areas",
    "GET /posts/by-area/de-sn",
    `GET /profiles/by-account/${B}`,
  ]);
});

it("finds a place in both languages without asking the hub, and tells a region from its town", async () => {
  const { api, requests } = memoryApi();
  await open(api, "/places");
  const field = await screen.findByTestId("area-search");
  const before = requests.length;
  for (const [words, found] of [
    ["munchen", ["Munich, Germany"]],
    [" ZURI", ["Zürich, Switzerland", "Zürich (region), Switzerland"]],
    // Those that begin with the words stand first.
    ["m", ["Munich, Germany", "Germany"]],
  ] as const) {
    await fireEvent.changeText(field, words);
    expect(names("areas-found")).toEqual(found);
  }
  await fireEvent.changeText(field, "Atlantis");
  expect(screen.getByText(/The list has no place with this name/)).toBeOnTheScreen();
  expect(requests.slice(before)).toEqual([]);
  // A country without regions leads to its posts.
  await fireEvent.changeText(field, "jap");
  await fireEvent.press(link("Japan"));
  expect(await screen.findByText(en["area.empty"])).toBeOnTheScreen();
  expect(screen).toHavePathname("/place/jp");
});

it("shows the posts of a region or town whose address asks for the places in it", async () => {
  await open(memoryApi().api, "/places/de-sn");
  expect(await screen.findByRole("heading", { name: "Saxony, Germany" })).toBeOnTheScreen();
});

it("says that the list has no such place, and reads a list that did not come again", async () => {
  await open(memoryApi().api, "/place/q1");
  expect(await screen.findByText(en["area.gone"])).toBeOnTheScreen();
  await screen.unmount();
  const memory = memoryApi();
  memory.queue("readAreas", refused({ kind: "unreachable" }));
  await open(memory.api, "/places/de");
  await fireEvent.press(await screen.findByRole("button", { name: en["common.tryAgain"] }));
  expect(await screen.findByRole("heading", { name: "Places in Germany" })).toBeOnTheScreen();
});

it("shows the place under a post as a link to its posts", async () => {
  const memory = memoryApi(world());
  memory.world.posts.set(B, [{ ...textPost(P, B, "Harbour", 1), area: areaOf("q2079") }]);
  await renderComments(memory, P);
  await fireEvent.press(await screen.findByRole("link", { name: "Place: Leipzig" }));
  await waitFor(() => expect(screen).toHavePathname("/place/q2079"));
});

it("lets the author of a post find its place, change it and take it off, and nobody else", async () => {
  const memory = memoryApi(world());
  await renderComments(memory, P);
  await screen.findByTestId("comments-timeline");
  expect(screen.queryByTestId("post-area")).toBeNull();
  await screen.unmount();
  await renderComments(memory, OWN_POST, OWN);
  expect(await screen.findByText(en["area.unset"])).toBeOnTheScreen();
  const press = async (name: string) =>
    fireEvent.press(await screen.findByRole("button", { name }));
  await press(en["area.change"]);
  await fireEvent.changeText(await screen.findByTestId("area-search"), "sax");
  await press("Saxony, Germany");
  expect(await screen.findByRole("link", { name: "Place: Saxony" })).toBeOnTheScreen();
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["area.changed"]);
  await press(en["area.change"]);
  await press(en["area.none"]);
  expect(await screen.findByText(en["area.unset"])).toBeOnTheScreen();
  // Also once more, since the hub can have one after an answer that was lost.
  await press(en["area.change"]);
  await press(en["area.none"]);
  expect(memory.requests.filter((request) => request.includes("/area "))).toEqual([
    `PUT /posts/${OWN_POST}/area de-sn`,
    `PUT /posts/${OWN_POST}/area null`,
    `PUT /posts/${OWN_POST}/area null`,
  ]);
});
