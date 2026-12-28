// What a person meets when somebody keeps photos on a computer of their
// own: the blur with one button, and the question below it once they press it.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { FeedScreen } from "../feed/FeedScreen";
import { PREVIEW_AFTER_MS } from "../state/images";
import { imagePost, memoryApi, NODE, photo, profileOf } from "../testing/memoryApi";
import { renderScreens, showRows } from "../testing/screens";
import { VisitorPost } from "../visitor/VisitorPost";

const en = MESSAGES.en;
const B = "b".repeat(32);
const hidden = { includeHiddenElements: true };
const kept = (id: string) => ({ ...photo(id), locations: [NODE] });

const world = () => ({
  profiles: new Map([[B, profileOf(B, "walker", "Walker")]]),
  posts: new Map([
    [B, [imagePost("p1", B, [kept("c1")], 2), imagePost("p2", B, [kept("c2"), kept("c3")], 1)]],
  ]),
  following: [B],
});

const press = async (name: string, at = 0) => {
  const button = screen.getAllByRole("button", { name })[at];
  if (button === undefined) throw new Error(`no button ${name}`);
  await fireEvent.press(button);
};

it("asks below the photo once pressed, keeps the blur after a no, and shows every photo of the person after a yes", async () => {
  const memory = memoryApi(world());
  const fetched = () => memory.requests.filter((request) => request.startsWith("GET /v1/objects/"));
  await renderScreens(memory.api, { index: () => <FeedScreen api={memory.api} /> }, "/");
  await screen.findAllByText("Walker");
  await showRows("home-feed", 0, 1);
  // One line and one button on each blur, and no question before a press.
  expect(await screen.findAllByText(en["node.kept"])).toHaveLength(2);
  expect(screen.getByTestId("images-p1-0-placeholder", hidden)).toBeTruthy();
  expect(screen.queryByTestId("confirm")).toBeNull();

  await press(en["node.show"]);
  const question = screen.getByTestId("confirm-question");
  expect(question).toHaveTextContent(/network address/);
  // It can be an organisation.
  expect(question).toHaveTextContent(/account that published this/);
  expect(question).not.toHaveTextContent(/person/);
  // The question takes the place of the words on its photo.
  expect(screen.getAllByText(en["node.kept"])).toHaveLength(1);
  await press(en["node.notNow"]);
  expect(screen.queryByTestId("confirm")).toBeNull();
  expect(screen.getByTestId("images-p1-0-placeholder", hidden)).toBeTruthy();
  expect(fetched()).toEqual([]);

  // From a set of two, below its buttons.
  await press(en["node.show"], 1);
  await fireEvent.press(screen.getByRole("checkbox", { name: en["node.always"] }));
  await press(en["node.yes"]);
  expect(await screen.findByTestId("images-p1-0-bytes", hidden)).toBeTruthy();
  expect(screen.queryByText(en["node.kept"])).toBeNull();
  expect(screen.queryByTestId("confirm")).toBeNull();
  await waitFor(() =>
    expect(fetched().sort()).toEqual(["c1", "c2", "c3"].map((id) => `GET /v1/objects/${id}`)),
  );
  expect(memory.api.nodeStorage().read()).toEqual([`${B}/${NODE}`]);
});

it.each([false, true])(
  "offers a visitor no answer that would be kept, with a relay: %s",
  async (relay) => {
    const id = `01${"a".repeat(64)}`;
    const { api } = memoryApi({
      ...world(),
      relay,
      posts: new Map([[B, [imagePost(id, B, [kept("c1")], 1)]]]),
    });
    await renderScreens(
      api,
      { "post-comments/[post]": () => <VisitorPost api={{ ...api, account: null }} post={id} /> },
      `/post-comments/${id}`,
    );
    await press(relay ? en["image.enlarge"] : en["node.show"]);
    if (relay) await press(en["node.direct"]);
    expect(screen.getByTestId("confirm-question")).toHaveTextContent(/until you leave this page/);
    expect(screen.queryByRole("checkbox")).toBeNull();
  },
);

it("shows a photo that came through Whitespace without a question, and says below it alone how to load directly", async () => {
  const memory = memoryApi({ ...world(), relay: true });
  await renderScreens(memory.api, { index: () => <FeedScreen api={memory.api} /> }, "/");
  await screen.findAllByText("Walker");
  await showRows("home-feed", 0, 1);
  expect(await screen.findByTestId("images-p1-0-bytes", hidden)).toBeTruthy();
  expect(screen.queryByText(en["node.kept"])).toBeNull();
  // The feed says nothing about it.
  expect(screen.queryByTestId("node-way")).toBeNull();
  await press(en["image.enlarge"]);
  expect(await screen.findByText(en["node.wayRelay"])).toBeTruthy();
  await press(en["node.direct"]);
  const question = screen.getByTestId("confirm-question");
  expect(question).toHaveTextContent(/network address/);
  expect(question).toHaveTextContent(/everything keeps coming through Whitespace/);
  await press(en["node.notNow"]);
  expect(memory.api.nodeStorage().read()).toBeNull();
  await press(en["node.direct"]);
  await fireEvent.press(screen.getByRole("checkbox", { name: en["node.always"] }));
  await press(en["node.yes"]);
  expect(await screen.findByText(en["node.wayDirect"])).toBeTruthy();
  expect(memory.api.nodeStorage().read()).toEqual([`${B}/${NODE}`]);
  await press(en["node.askAgain"]);
  expect(await screen.findByText(en["node.wayRelay"])).toBeTruthy();
  expect(memory.api.nodeStorage().read()).toEqual([]);
});

it.each([
  ["missing", "image.failed.missing"],
  ["signed_in_only", "image.failed.signedInOnly"],
] as const)(
  "offers no other way to a photo the hub refuses, also alone: %s",
  async (failure, said) => {
    const images = new Map([["c3", { kind: "failed", failure } as const]]);
    const memory = memoryApi({ ...world(), relay: true, images });
    await renderScreens(memory.api, { index: () => <FeedScreen api={memory.api} /> }, "/");
    await screen.findAllByText("Walker");
    await showRows("home-feed", 0, 1);
    await press(en["image.next"]);
    expect(await screen.findByText(en[said])).toBeTruthy();
    expect(screen.queryByTestId("node-way")).toBeNull();
    await press(en["image.previous"]);
    await press(en["image.enlarge"], 1);
    const viewer = within(await screen.findByTestId("photo-viewer"));
    expect(viewer.getByTestId("node-way")).toBeTruthy();
    await fireEvent.press(viewer.getByRole("button", { name: en["image.next"] }));
    expect(await viewer.findByText(en[said])).toBeTruthy();
    expect(screen.queryByTestId("node-way")).toBeNull();
    expect(screen.queryByText(en["common.tryAgain"])).toBeNull();
  },
);

it("keeps the blur under a photo the relay did not bring, then the hub's preview, with another try and the direct way", async () => {
  const failed = { kind: "failed", failure: "not_relayed" } as const;
  const preview = { uri: "memory:small", width: 40, height: 50, bytes: 1, release: () => {} };
  let comes: (decoded: typeof preview) => void = () => {};
  const previews = new Map([["c1", new Promise<typeof preview>((resolve) => (comes = resolve))]]);
  const images = new Map([["c1", failed]]);
  const memory = memoryApi({ ...world(), relay: true, images, previews });
  await renderScreens(memory.api, { index: () => <FeedScreen api={memory.api} /> }, "/");
  await screen.findAllByText("Walker");
  await showRows("home-feed", 0, 1);
  expect(await screen.findByText(en["image.failed.notRelayed"])).toBeTruthy();
  const behind = () => screen.getByTestId("images-p1-0-placeholder", hidden).props["source"];
  expect(behind()).toMatchObject([{ uri: expect.stringMatching(/^data:image/) }]);
  comes(preview);
  const drawn = [{ uri: preview.uri }];
  await waitFor(() => expect(behind()).toMatchObject(drawn), { timeout: 20 * PREVIEW_AFTER_MS });
  expect(screen.getByText(en["image.failed.notRelayed"])).toBeTruthy();
  expect(screen.getByTestId("node-way")).toHaveTextContent(new RegExp(en["node.direct"]));
  memory.world.images.delete("c1");
  await press(en["common.tryAgain"]);
  expect(await screen.findByTestId("images-p1-0-bytes", hidden)).toBeTruthy();
  expect(screen.queryByTestId("node-way")).toBeNull();
  expect(memory.requests.filter((request) => request.startsWith("GET /v1/objects/"))).toEqual([]);
});
