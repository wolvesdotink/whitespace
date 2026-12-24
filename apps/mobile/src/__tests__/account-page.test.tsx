// Another account's page by handle: its states, its posts, the follow
// control with each of the hub's answers, and no numbers anywhere.

import { MESSAGES } from "@whitespace/i18n";
import { palettes } from "@whitespace/ui";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen, within } from "expo-router/testing-library";
import { Linking } from "react-native";
import { inSentence, LONG_HANDLE, LONG_NAME, RTL_NAME, RTL_TEXT } from "../testing/fixtures";
import {
  deferred,
  memoryApi,
  OWN,
  profileOf,
  refused,
  textPost,
  type World,
} from "../testing/memoryApi";
import { type Look, renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const de = MESSAGES.de;
const B = "b".repeat(32);
const C = "c".repeat(32);
// 300 graphemes with 5 line breaks: the most a bio may hold.
const LONG_BIO = Array.from({ length: 6 }, (_, i) => `${i + 1}`.padEnd(49, "ü")).join("\n");

function world(): Partial<World> {
  return {
    profiles: new Map([
      [B, profileOf(B, LONG_HANDLE, LONG_NAME, LONG_BIO)],
      [C, profileOf(C, "noa", RTL_NAME, RTL_TEXT)],
      [OWN, profileOf(OWN, "quill", "Quill")],
    ]),
    posts: new Map([
      [
        B,
        [
          textPost("b2", B, "Second post", 1_800_000_200),
          textPost("b1", B, "First post", 1_800_000_100),
        ],
      ],
    ]),
  };
}

async function openPage(memory: ReturnType<typeof memoryApi>, path: string, look: Look = {}) {
  await renderScreens(memory.api, {}, path, look);
}

const followButton = () => screen.findByRole("button", { name: en["follow.follow"] });

describe("a found page", () => {
  it.each(["light", "dark"] as const)(
    "shows a 60-character name, the handle, a full bio and the posts in %s",
    async (scheme) => {
      const memory = memoryApi(world());
      await openPage(memory, `/u/${LONG_HANDLE}`, { scheme });
      const name = await screen.findByRole("heading", { name: LONG_NAME });
      expect(name).toHaveStyle({ color: palettes[scheme].onPanel });
      expect(screen.getByText(`@${LONG_HANDLE}`)).toBeOnTheScreen();
      expect(screen.getByText(LONG_BIO)).toBeOnTheScreen();
      expect(await screen.findByText("Second post")).toBeOnTheScreen();
      expect(screen.getByText("First post")).toBeOnTheScreen();
    },
  );

  it("shows no numbers about the account", async () => {
    const memory = memoryApi({ ...world(), followers: [B] });
    await openPage(memory, `/u/${LONG_HANDLE}`);
    await screen.findByText("Second post");
    expect(screen.getByTestId("account-page")).not.toHaveTextContent(/\d+ (people|follow)/i);
    expect(memory.requests).not.toContain("GET /social/me");
  });

  it("keeps a right-to-left name and bio, and says when there are no posts", async () => {
    await openPage(memoryApi(world()), "/u/noa");
    expect(await screen.findByRole("heading", { name: RTL_NAME })).toBeOnTheScreen();
    expect(screen.getByText(RTL_TEXT)).toBeOnTheScreen();
    expect(
      await screen.findByText(`${inSentence(RTL_NAME)} has not posted anything yet.`),
    ).toBeOnTheScreen();
  });

  it("shows the title as the person's word and each link as the address it opens once it is pressed", async () => {
    const opened = jest.spyOn(Linking, "openURL").mockResolvedValue();
    const links = [
      "https://example.org/",
      "https://example.org/moss?a=1",
      // The hub sends none of these.
      "javascript:alert(1)",
      "https://bank.example@example.org/",
      "https://nоrth.example/",
    ];
    const profile = { ...profileOf(C, "noa", "Noa"), links, title: "Baker" };
    await openPage(memoryApi({ profiles: new Map([[C, profile]]) }), "/u/noa");
    await fireEvent.press(await screen.findByRole("link", { name: "example.org/moss?a=1" }));
    expect(within(screen.getByTestId("page-links")).getAllByRole("link")).toHaveLength(2);
    expect(screen.getByRole("link", { name: "example.org" })).toBeOnTheScreen();
    expect(screen.getByText(`Says about themselves: ${inSentence("Baker")}`)).toBeOnTheScreen();
    expect(opened.mock.calls).toEqual([["https://example.org/moss?a=1"]]);
  });

  it("shows the legal notice once it is asked for", async () => {
    const legal_notice = "Noa Reed\n1 Moss Lane";
    const profile = { ...profileOf(C, "noa", "Noa"), legal_notice };
    await openPage(memoryApi({ profiles: new Map([[C, profile]]) }), "/u/noa");
    const button = await screen.findByRole("button", { name: en["organisation.notice"] });
    expect(screen.queryByText(legal_notice)).toBeNull();
    await fireEvent.press(button);
    expect(screen.getByText(legal_notice)).toBeOnTheScreen();
  });

  it("leads to the organisations the person shows, and names none they hide", async () => {
    const page = { description: "", invitations: [], website: "https://a.example", verifiedAt: 1 };
    const member = { account: C, role: "member" as const };
    const organisations = new Map([
      ["1".repeat(32), { ...page, name: "Studio North", members: [member] }],
      ["2".repeat(32), { ...page, name: "Night Shift", members: [{ ...member, hidden: true }] }],
    ]);
    const memory = memoryApi({ ...world(), organisations });
    await renderScreens(
      memory.api,
      { _layout: () => <Stack />, "organisation-page/[organisation]": () => null },
      "/u/noa",
    );
    const link = await screen.findByRole("link", { name: /Studio North/ });
    expect(screen.queryByText(/Night Shift/)).toBeNull();
    await fireEvent.press(link);
    expect(screen).toHavePathname(`/organisation-page/${"1".repeat(32)}`);
    // A second read would tell the hub how long the person was away.
    await act(async () => router.back());
    expect(screen).toHavePathname("/u/noa");
    expect(memory.count("GET /organisations/of/")).toBe(1);
  });

  it("keeps what failed on screen while the organisations are read again", async () => {
    const { api } = memoryApi(world());
    const again = deferred<Awaited<ReturnType<typeof api.organisations.readShownBy>>>();
    const readShownBy = jest
      .fn(() => again.promise)
      .mockResolvedValueOnce(refused({ kind: "server" }));
    const organisations = { ...api.organisations, readShownBy };
    await renderScreens({ ...api, organisations }, {}, "/u/noa");
    const retry = await screen.findByRole("button", { name: en["common.tryAgain"] });
    await fireEvent.press(retry);
    expect(screen.getByRole("button", { name: en["common.tryAgain"] })).toBe(retry);
    const found = { id: "1".repeat(32), name: "Studio North", website: "https://a.example" };
    await act(async () => again.resolve({ ok: true, value: { items: [found], nextCursor: null } }));
    expect(screen.getByRole("link", { name: /Studio North/ })).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
  });

  it("takes the handle with an @ and in capitals", async () => {
    await openPage(memoryApi(world()), "/u/@NOA");
    expect(await screen.findByRole("heading", { name: RTL_NAME })).toBeOnTheScreen();
  });

  it("speaks German", async () => {
    await openPage(memoryApi(world()), "/u/noa", { locale: "de" });
    expect(await screen.findByRole("button", { name: de["follow.follow"] })).toBeOnTheScreen();
    expect(screen.getByRole("button", { name: de["accountPage.refresh"] })).toBeOnTheScreen();
  });

  it("says why the posts did not load and tries again", async () => {
    const memory = memoryApi(world());
    memory.queue("readPostsOf", refused({ kind: "unreachable" }));
    await openPage(memory, `/u/${LONG_HANDLE}`);
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    await fireEvent.press(
      screen.getAllByRole("button", { name: en["common.tryAgain"] })[0] as never,
    );
    expect(await screen.findByText("Second post")).toBeOnTheScreen();
  });
});

describe("following", () => {
  it("follows and unfollows without asking, and the hub gets each once", async () => {
    const memory = memoryApi(world());
    await openPage(memory, "/u/noa");
    await fireEvent.press(await followButton());
    // The button shows the result; the sentence is for screen readers alone.
    const unfollow = await screen.findByRole("button", { name: en["follow.unfollow"] });
    expect(screen.getByTestId("follow-control")).toHaveTextContent(en["follow.unfollow"]);
    expect(screen.getByTestId("announcements")).toHaveTextContent(
      `You follow ${inSentence(RTL_NAME)}.`,
    );
    await fireEvent.press(unfollow);
    expect(await followButton()).toBeOnTheScreen();
    expect(screen.getByTestId("announcements")).toHaveTextContent(
      `You no longer follow ${inSentence(RTL_NAME)}.`,
    );
    expect(memory.requests.filter((r) => r.includes("/social/following/"))).toEqual([
      `GET /social/following/${C}`,
      `PUT /social/following/${C}`,
      `DELETE /social/following/${C}`,
    ]);
    expect(memory.world.following).toEqual([]);
  });

  it("says that it is checking until the hub answers", async () => {
    const memory = memoryApi(world());
    memory.queue("readFollow", new Promise(() => {}));
    await openPage(memory, "/u/noa");
    expect(await screen.findByText(en["follow.checking"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["follow.follow"] })).toBeNull();
  });

  it("shows the change in flight in German", async () => {
    const memory = memoryApi(world());
    const answer = deferred<{ ok: true; value: null }>();
    memory.queue("setFollow", answer.promise);
    await openPage(memory, "/u/noa", { locale: "de" });
    await fireEvent.press(await screen.findByRole("button", { name: de["follow.follow"] }));
    expect(screen.getByRole("button", { name: "Folgen …" })).toBeDisabled();
    answer.resolve({ ok: true, value: null });
    expect(await screen.findByRole("button", { name: "Entfolgen" })).toBeOnTheScreen();
  });

  it("shows the change in flight and takes no second press", async () => {
    const memory = memoryApi(world());
    const answer = deferred<{ ok: true; value: null }>();
    memory.queue("setFollow", answer.promise);
    await openPage(memory, "/u/noa");
    await fireEvent.press(await followButton());
    const busy = screen.getByRole("button", { name: en["follow.following"] });
    expect(busy).toBeDisabled();
    await fireEvent.press(busy);
    answer.resolve({ ok: true, value: null });
    expect(await screen.findByRole("button", { name: en["follow.unfollow"] })).toBeOnTheScreen();
    expect(memory.count("PUT /social/following/")).toBe(1);
  });

  it("says that the following limit is reached and stays unfollowed", async () => {
    const memory = memoryApi(world());
    memory.queue("setFollow", refused({ kind: "following_limit" }));
    await openPage(memory, "/u/noa");
    await fireEvent.press(await followButton());
    expect(await screen.findByText(en["problem.followingLimit"])).toBeOnTheScreen();
    expect(screen.getByRole("button", { name: en["follow.follow"] })).toBeEnabled();
  });

  it("says that the account no longer exists", async () => {
    const memory = memoryApi({ ...world(), deleted: new Set([C]) });
    await openPage(memory, "/u/noa");
    await fireEvent.press(await followButton());
    expect(await screen.findByText(en["problem.accountDeleted"])).toBeOnTheScreen();
    expect(memory.world.following).toEqual([]);
  });

  it("says why it could not tell whether you follow, and asks again", async () => {
    const memory = memoryApi({ ...world(), following: [C] });
    memory.queue("readFollow", refused({ kind: "server" }));
    await openPage(memory, "/u/noa");
    expect(await screen.findByText(en["problem.server"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
    expect(await screen.findByRole("button", { name: en["follow.unfollow"] })).toBeOnTheScreen();
  });

  it("puts the follow control in a bottom bar with targets of at least 44 pt", async () => {
    await openPage(memoryApi(world()), "/u/noa");
    const button = await followButton();
    expect(button).toHaveStyle({ minHeight: 44 });
    expect(screen.getByTestId("account-actions")).toBeOnTheScreen();
  });
});

it("asks nothing about requests to work together in a build that does not offer them", async () => {
  const memory = memoryApi(world());
  await openPage(memory, "/u/noa");
  await followButton();
  expect(memory.count("GET /collaborations")).toBe(0);
});

it("leads from another account's page to the form that reports its profile", async () => {
  await renderScreens(memoryApi(world()).api, { "report/profile/[account]": () => null }, "/u/noa");
  const name = `Report the profile of ${inSentence(RTL_NAME)}`;
  await fireEvent.press(await screen.findByRole("link", { name }));
  expect(screen).toHavePathname(`/report/profile/${C}`);
});

describe("a page that is not there", () => {
  it("says no one has an unknown handle", async () => {
    const memory = memoryApi(world());
    await openPage(memory, "/u/nobody");
    expect(
      await screen.findByRole("heading", { name: en["accountPage.missingTitle"] }),
    ).toBeOnTheScreen();
    expect(screen.getByText(new RegExp(`@${inSentence("nobody")}`))).toBeOnTheScreen();
    expect(memory.requests).toEqual(["GET /profiles/nobody"]);
  });

  it("asks the hub nothing for a handle the rules rule out", async () => {
    const memory = memoryApi(world());
    await openPage(memory, "/u/a");
    expect(
      await screen.findByRole("heading", { name: en["accountPage.missingTitle"] }),
    ).toBeOnTheScreen();
    expect(memory.requests).toEqual([]);
  });

  it("says only what it knows when a free handle comes with a link to another account", async () => {
    // A link anyone can craft: no one has the handle, and the account id is
    // C's. The app cannot know that C ever had the handle.
    const memory = memoryApi(world());
    await openPage(memory, `/u/officialbank?account=${C}`);
    expect(
      await screen.findByRole("heading", { name: en["accountPage.linkedTitle"] }),
    ).toBeOnTheScreen();
    expect(
      screen.getByText(
        `No one uses @${inSentence("officialbank")} now. The link also names an account, which uses @${inSentence("noa")} and the name ${inSentence(RTL_NAME)}. Whoever made the link chose that account, so it may not be the one you are looking for.`,
      ),
    ).toBeOnTheScreen();
    expect(screen.queryByText(/new handle|now uses/)).toBeNull();
    // The way to that account is there, but it is not the page's main action.
    const open = screen.getByRole("link", { name: `Open @${inSentence("noa")}` });
    expect(open).toHaveStyle({ backgroundColor: undefined });
    await fireEvent.press(open);
    expect(await screen.findByRole("heading", { name: RTL_NAME })).toBeOnTheScreen();
  });

  it("says it in German", async () => {
    const memory = memoryApi(world());
    await openPage(memory, `/u/officialbank?account=${C}`, { locale: "de" });
    expect(
      await screen.findByRole("heading", { name: de["accountPage.linkedTitle"] }),
    ).toBeOnTheScreen();
    expect(
      screen.getByText(
        `Gerade nutzt niemand @${inSentence("officialbank")}. Der Link nennt außerdem ein Konto mit dem Handle @${inSentence("noa")} und dem Namen ${inSentence(RTL_NAME)}. Wer den Link erstellt hat, hat dieses Konto gewählt. Es muss nicht das sein, das du suchst.`,
      ),
    ).toBeOnTheScreen();
  });

  it("shows the handle's own account when a link names another one", async () => {
    // A link anyone can craft: the handle is B's, the account id is C's.
    const memory = memoryApi(world());
    await openPage(memory, `/u/${LONG_HANDLE}?account=${C}`);
    expect(await screen.findByRole("heading", { name: LONG_NAME })).toBeOnTheScreen();
    expect(screen.queryByText(en["accountPage.linkedTitle"])).toBeNull();
    expect(screen.queryByText(new RegExp(RTL_NAME))).toBeNull();
    expect(memory.requests).not.toContain(`GET /profiles/by-account/${C}`);
  });

  it("says that the account a link names was deleted, not that the handle's account was", async () => {
    const D = "d".repeat(32);
    const memory = memoryApi({ ...world(), deleted: new Set([D]) });
    await openPage(memory, `/u/gone?account=${D}`);
    expect(
      await screen.findByRole("heading", { name: en["accountPage.linkedTitle"] }),
    ).toBeOnTheScreen();
    expect(
      screen.getByText(
        `No one uses @${inSentence("gone")} now. The link also names an account, which was deleted.`,
      ),
    ).toBeOnTheScreen();
    expect(memory.requests).toEqual([
      "GET /profiles/gone",
      `GET /profiles/by-account/${D}`,
      `GET /identity/accounts/${D}/deletion`,
    ]);
  });

  it("says why the page did not load and tries again", async () => {
    const memory = memoryApi(world());
    memory.queue("readProfileByHandle", refused({ kind: "unreachable" }));
    await openPage(memory, "/u/noa");
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
    expect(await screen.findByRole("heading", { name: RTL_NAME })).toBeOnTheScreen();
  });

  it("opens the profile tab for the account's own handle", async () => {
    await openPage(memoryApi(world()), "/u/quill");
    expect(await screen.findByText("profile screen")).toBeOnTheScreen();
    expect(screen).toHavePathname("/profile");
  });

  it("leaves a screen alone that opened over the page of the own handle", async () => {
    const memory = memoryApi(world());
    const answer = deferred<{ ok: true; value: ReturnType<typeof profileOf> }>();
    memory.queue("readProfileByHandle", answer.promise);
    await renderScreens(memory.api, { _layout: () => <Stack /> }, "/u/quill");
    await act(async () => router.push("/followers"));
    await act(async () => answer.resolve({ ok: true, value: profileOf(OWN, "quill", "Quill") }));
    expect(screen).toHavePathname("/followers");
  });
});
