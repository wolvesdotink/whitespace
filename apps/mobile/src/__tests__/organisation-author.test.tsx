// What an organisation published, where people read it: under its name, with
// the way to its page and from there to its stories.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, within } from "expo-router/testing-library";
import LikersRoute from "../app/likes/[post]";
import { FeedScreen } from "../feed/FeedScreen";
import { PublicPageScreen } from "../organisations/PublicPageScreen";
import type { AccountApi } from "../session/controller";
import { StoriesScreen } from "../stories/StoriesScreen";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, textPost } from "../testing/memoryApi";
import type { StoredOrganisation } from "../testing/memoryPages";
import { renderScreens } from "../testing/screens";

jest.mock("../members/offered", () => ({ PLACES_OFFERED: true, VOICES_OFFERED: true }));
let mockApi: AccountApi;
jest.mock("../session/SessionProvider", () => ({ useAccountApi: () => mockApi }));

const en = MESSAGES.en;
const NORTH = "a1".repeat(16);
const GONE = "a2".repeat(16);
const POST = `01${"1".repeat(64)}`;
const NOW = 1_800_000_000;

/** Studio North with its `members`, and an account that has neither a profile nor a public page. */
const hub = (members: StoredOrganisation["members"] = []) =>
  memoryApi({
    likes: new Map([[POST, [GONE, "a3".repeat(16)]]]),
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
            id: "s1",
            account: NORTH,
            content: { kind: "text" as const, text: "The ink is dry." },
            language: "en",
            paidPartnership: false,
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
  await fireEvent.press(await screen.findByRole("link", { name: en["stories.open"] }));
  expect(await screen.findByRole("heading", { name: "Studio North" })).toBeOnTheScreen();
  expect(screen.getByText("The ink is dry.")).toBeOnTheScreen();
});

const openMenu = async (api: AccountApi) => {
  mockApi = api;
  await renderScreens(api, {
    index: () => <PublicPageScreen api={api} id={NORTH} />,
    "likes/[post]": LikersRoute,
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
