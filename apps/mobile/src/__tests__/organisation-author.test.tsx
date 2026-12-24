// What an organisation published, where people read it: under its name, with
// the way to its page and from there to its stories.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen } from "expo-router/testing-library";
import { FeedScreen } from "../feed/FeedScreen";
import { PublicPageScreen } from "../organisations/PublicPageScreen";
import { StoriesScreen } from "../stories/StoriesScreen";
import { inSentence } from "../testing/fixtures";
import { memoryApi, textPost } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

jest.mock("../members/offered", () => ({ PLACES_OFFERED: true, VOICES_OFFERED: true }));

const en = MESSAGES.en;
const NORTH = "a1".repeat(16);
const GONE = "a2".repeat(16);
const NOW = 1_800_000_000;

/** Studio North, and an account that has neither a profile nor a public page. */
const hub = () =>
  memoryApi({
    following: [NORTH, GONE],
    posts: new Map([
      [NORTH, [textPost("1".repeat(64), NORTH, "Doors open at eight", 2)]],
      [GONE, [textPost("2".repeat(64), GONE, "The last one", 1)]],
    ]),
    organisations: new Map([
      [
        NORTH,
        {
          name: "Studio North",
          description: "Prints and paper.",
          invitations: [],
          members: [],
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

it("says that nothing is there for an account with neither a profile nor a page", async () => {
  const { api } = hub();
  await renderScreens(api, { index: () => <StoriesScreen api={api} account={GONE} /> });
  expect(await screen.findByText(en["stories.missing"])).toBeOnTheScreen();
});
