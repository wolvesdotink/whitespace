// What a person meets when somebody keeps photos on a computer of their
// own: the blur with one button, and the question below it once they press it.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor } from "expo-router/testing-library";
import { FeedScreen } from "../feed/FeedScreen";
import { imagePost, memoryApi, NODE, photo, profileOf } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";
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
  await fireEvent(screen.getByTestId("home-feed"), "viewableItemsChanged", {
    viewableItems: [{ index: 0 }, { index: 1 }],
    changed: [],
  });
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

it("offers a visitor no answer that would be kept", async () => {
  const id = `01${"a".repeat(64)}`;
  const { api } = memoryApi({
    ...world(),
    posts: new Map([[B, [imagePost(id, B, [kept("c1")], 1)]]]),
  });
  await renderScreens(
    api,
    { "post-comments/[post]": () => <VisitorPost api={{ ...api, account: null }} post={id} /> },
    `/post-comments/${id}`,
  );
  await screen.findByText(en["node.kept"]);
  await press(en["node.show"]);
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(/until you leave this page/);
  expect(screen.queryByRole("checkbox")).toBeNull();
});
