// The collections in Explore: where people read them, what an author sees of
// them and how they leave.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import CollectionRoute from "../app/collection/[id]";
import { OwnCollectionsScreen, PostCollections } from "../collections/OwnCollections";
import { ExploreScreen } from "../explore/ExploreScreen";
import type { AccountApi, OwnCollection } from "../session/controller";
import { B, C, D, press, world } from "../testing/comments";
import { memoryApi, OWN, refused, textPost } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

let mockApi: AccountApi;
jest.mock("../session/SessionProvider", () => ({ useAccountApi: () => mockApi }));

const en = MESSAGES.en;
const NORTH = "c".repeat(32);
const [LAKE = "", PIER = ""] = ["01", "02"].map((byte) => byte.repeat(33));

const collection = (id: string, name: string, post_id: string): OwnCollection => ({
  id: id.repeat(32),
  title: { en: name, de: `${name} (de)` },
  sentence: { en: "Before the day begins.", de: "Bevor der Tag beginnt." },
  ends_at: 1_800_000_000,
  post_id,
});
const water = [collection("1", "Quiet water", LAKE), collection("2", "Wood", PIER)];

const open = async (
  memory: ReturnType<typeof memoryApi>,
  organisation?: string,
  locale: "en" | "de" = "en",
) => {
  const index = () => (
    <OwnCollectionsScreen api={memory.api} {...(organisation !== undefined && { organisation })} />
  );
  await renderScreens(memory.api, { index }, "/", { locale });
};

it("shows an author each collection until its end, and takes one post out and leaves the other", async () => {
  const memory = memoryApi({ ownCollections: new Map([[OWN, water]]) });
  await open(memory);
  expect(await screen.findByRole("heading", { name: "Quiet water" })).toBeOnTheScreen();
  expect(screen.getAllByText("Until January 15, 2027")).toHaveLength(2);
  await press(`${en["collections.mine.takeOut"]}: Quiet water`);
  await waitFor(() => expect(screen.queryByText("Quiet water")).toBeNull());
  expect(screen.getByText("Wood")).toBeOnTheScreen();
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["collections.mine.takenOut"]);
  expect(memory.requests).toEqual([
    "GET /posts/collections/mine",
    `PUT /posts/${LAKE}/collections true`,
  ]);
});

it("keeps a post in the list that the hub did not take out, and says why", async () => {
  const memory = memoryApi({ ownCollections: new Map([[OWN, water]]) });
  memory.queue("keepOut", refused({ kind: "unreachable" }));
  await open(memory);
  await screen.findByText("Quiet water");
  await press(`${en["collections.mine.takeOut"]}: Quiet water`);
  expect(await screen.findByTestId("change-failed")).toHaveTextContent(
    `${en["problem.unreachable"]}${en["common.tryAgain"]}`,
  );
  expect(screen.getByText("Quiet water")).toBeOnTheScreen();
  await press(en["common.tryAgain"]);
  await waitFor(() => expect(screen.queryByText("Quiet water")).toBeNull());
});

it("takes all posts of an organisation out with one choice, in the words of its editors (de)", async () => {
  const de = MESSAGES.de;
  const memory = memoryApi({ ownCollections: new Map([[NORTH, water]]) });
  await open(memory, NORTH, "de");
  expect(await screen.findByText("Quiet water (de)")).toBeOnTheScreen();
  await press(de["collections.mine.no"]);
  expect(await screen.findByText(de["collections.voice.none"])).toBeOnTheScreen();
  expect(screen.getByTestId("own-collections-choice-now")).toHaveTextContent(
    de["collections.voice.nowNo"],
  );
  expect(memory.requests).toEqual([
    `GET /posts/collections/mine?organisation=${NORTH}`,
    `PUT /posts/collections/mine?organisation=${NORTH} true`,
    `GET /posts/collections/mine?organisation=${NORTH}`,
  ]);
});

it("lets an author keep one post out before anybody chose it", async () => {
  const memory = memoryApi();
  const index = () => <PostCollections api={memory.api} post={LAKE} />;
  await renderScreens(memory.api, { index }, "/");
  expect(await screen.findByText(en["collections.post.nowYes"])).toBeOnTheScreen();
  await press(en["collections.post.no"]);
  await waitFor(() =>
    expect(screen.getByTestId("post-collections-now")).toHaveTextContent(
      en["collections.post.nowNo"],
    ),
  );
  expect(memory.requests).toEqual([
    `GET /posts/${LAKE}/collections`,
    `PUT /posts/${LAKE}/collections true`,
  ]);
});

const words = (n: number, author: string) =>
  textPost(`01${"0".repeat(63)}${n}`, author, `Words ${n}`, 1_800_000_000 + n);
const [first, second, third] = [words(1, B), words(2, C), words(3, D)];
const lake = {
  id: "a".repeat(32),
  title: { en: "Quiet water", de: "Stilles Wasser" },
  sentence: { en: "Before the day begins.", de: "Bevor der Tag beginnt." },
  ends_at: 1_800_000_000,
  posts: [second.id, third.id, first.id],
};

const explore = async (memory: ReturnType<typeof memoryApi>, url = "/") => {
  mockApi = memory.api;
  const index = () => <ExploreScreen api={memory.api} />;
  await renderScreens(memory.api, { index, "collection/[id]": CollectionRoute }, url);
};
const posts = new Map([
  [B, [first]],
  [C, [second]],
  [D, [third]],
]);

it("leads from Explore to a collection in the order of the team, says how it is sorted, and names no post to the hub", async () => {
  const memory = memoryApi({ ...world(), posts, blocked: [D], collections: [lake] });
  await explore(memory);
  const above = within(await screen.findByTestId("explore-collections"));
  expect(above.getByText("Before the day begins.")).toBeOnTheScreen();
  // Not beside the signed read of the blocked accounts, which the sample waits for.
  const order = memory.requests.filter((r) => /^GET .(social.blocks|posts.(explore|coll))/.test(r));
  expect(order.map((request) => request.split("?")[0])).toEqual([
    "GET /social/blocks",
    "GET /posts/explore",
    "GET /posts/collections",
  ]);
  const before = memory.requests.length;
  await fireEvent.press(
    above.getByRole("link", { name: `${en["collections.open"]}: Quiet water` }),
  );
  expect(await screen.findByRole("heading", { name: "Quiet water" })).toBeOnTheScreen();
  expect(screen.getByText("Until January 15, 2027")).toBeOnTheScreen();
  expect(screen.getByText(en["collections.rule"])).toBeOnTheScreen();
  await screen.findByText("Words 2");
  const shown = within(screen.getByTestId("collection")).getAllByText(/^Words/);
  expect(shown.map(({ props }) => props["children"])).toEqual(["Words 2", "Words 1"]);
  const sent = memory.requests.slice(before);
  expect(sent.filter((request) => !request.startsWith("GET /profiles/by-account/"))).toEqual([
    `GET /posts/collections/${lake.id}`,
  ]);
});

it("shows nothing of collections in Explore while none runs or the hub does not name them", async () => {
  const memory = memoryApi({ ...world(), posts });
  await explore(memory);
  await screen.findByText("Words 3");
  expect(screen.queryByTestId("explore-collections")).toBeNull();
  await screen.unmount();
  const failing = memoryApi({ ...world(), posts, collections: [lake] });
  failing.queue("readCollections", refused({ kind: "unreachable" }));
  await explore(failing);
  await screen.findByText("Words 3");
  expect(screen.queryByTestId("explore-collections")).toBeNull();
  await fireEvent.press(screen.getByRole("button", { name: en["explore.refresh"] }));
  expect(await screen.findByTestId("explore-collections")).toBeOnTheScreen();
});

it("says that a collection has ended, and that an address that names none leads nowhere", async () => {
  await explore(memoryApi(world()), `/collection/${lake.id}`);
  expect(await screen.findByText(en["problem.collectionGone"])).toBeOnTheScreen();
  await screen.unmount();
  await explore(memoryApi(world()), "/collection/lake");
  expect(await screen.findByText(en["notFound.body"])).toBeOnTheScreen();
});
