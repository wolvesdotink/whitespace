// The account's own lists of followers and followed accounts.

import { MESSAGES } from "@whitespace/i18n";
import { Stack } from "expo-router";
import { fireEvent, screen, within } from "expo-router/testing-library";
import { AccessibilityInfo } from "react-native";
import { PeopleList } from "../people/PeopleList";
import { inSentence, LONG_HANDLE, LONG_NAME, RTL_NAME } from "../testing/fixtures";
import { memoryApi, profileOf, refused, type World } from "../testing/memoryApi";
import { type Look, renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const de = MESSAGES.de;
const B = "b".repeat(32);
const C = "c".repeat(32);
const D = "d".repeat(32);

function world(): Partial<World> {
  return {
    profiles: new Map([
      [B, profileOf(B, LONG_HANDLE, LONG_NAME)],
      [C, profileOf(C, "noa", RTL_NAME)],
    ]),
    followers: [B, C, D],
    following: [C],
  };
}

/** The list in a stack, as in the app: a page opened from it goes on top, and Back returns to it. */
async function renderList(
  memory: ReturnType<typeof memoryApi>,
  list: "followers" | "following",
  look: Look = {},
) {
  await renderScreens(
    memory.api,
    {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => <PeopleList api={memory.api} list={list} />,
      "project-page/[project]": () => null,
    },
    "/",
    look,
  );
}

describe("the followers list", () => {
  it("shows each account with its name and handle, and one without a profile", async () => {
    const memory = memoryApi(world());
    await renderList(memory, "followers");
    expect(await screen.findByText(LONG_NAME)).toBeOnTheScreen();
    expect(screen.getByText(`@${LONG_HANDLE}`)).toBeOnTheScreen();
    expect(screen.getByText(RTL_NAME)).toBeOnTheScreen();
    expect(screen.getByText(en["people.noProfile"])).toBeOnTheScreen();
    expect(screen.getByText(en["people.private"])).toBeOnTheScreen();
    expect(memory.requests[0]).toBe("GET /social/followers");
  });

  it("leads from a row to that account's page", async () => {
    await renderList(memoryApi(world()), "followers");
    await fireEvent.press(
      await screen.findByRole("link", {
        name: `${inSentence(RTL_NAME)}, @${inSentence("noa")}, open their page`,
      }),
    );
    expect(screen).toHavePathname("/u/noa");
    expect(screen).toHaveSearchParams({ handle: "noa", account: C });
  });

  it("removes a follower after asking, and the hub gets it once", async () => {
    const memory = memoryApi(world());
    await renderList(memory, "followers");
    await screen.findByText(RTL_NAME);
    const [, second] = screen.getAllByRole("button", { name: en["people.remove"] });
    await fireEvent.press(second as never);
    expect(
      screen.getByText(
        `Remove ${inSentence(RTL_NAME)} from the accounts that follow you? They can follow you again.`,
      ),
    ).toBeOnTheScreen();
    expect(memory.count("DELETE")).toBe(0);
    await fireEvent.press(
      within(screen.getByTestId("confirm")).getByRole("button", { name: en["people.remove"] }),
    );
    expect(await screen.findByText(LONG_NAME)).toBeOnTheScreen();
    expect(screen.queryByText(RTL_NAME)).toBeNull();
    expect(memory.requests.filter((r) => r.startsWith("DELETE"))).toEqual([
      `DELETE /social/followers/${C}`,
    ]);
    expect(memory.world.followers).toEqual([B, D]);
  });

  it("moves focus to the start of the list and says who was removed", async () => {
    const memory = memoryApi(world());
    await renderList(memory, "followers");
    await screen.findByText(RTL_NAME);
    const [, second] = screen.getAllByRole("button", { name: en["people.remove"] });
    await fireEvent.press(second as never);
    const moved = jest.spyOn(AccessibilityInfo, "sendAccessibilityEvent").mockClear();
    await fireEvent.press(
      within(screen.getByTestId("confirm")).getByRole("button", { name: en["people.remove"] }),
    );
    await screen.findByText(LONG_NAME);
    expect(moved.mock.calls).toEqual([
      [
        expect.objectContaining({ props: expect.objectContaining({ testID: "timeline-start" }) }),
        "focus",
      ],
    ]);
    expect(screen.getByTestId("announcements")).toHaveTextContent(
      `${inSentence(RTL_NAME)} no longer follows you.`,
    );
    moved.mockRestore();
  });

  it("removes nothing when the person cancels", async () => {
    const memory = memoryApi(world());
    await renderList(memory, "followers");
    await screen.findByText(RTL_NAME);
    await fireEvent.press(screen.getAllByRole("button", { name: en["people.remove"] })[0] as never);
    await fireEvent.press(screen.getByRole("button", { name: en["common.cancel"] }));
    expect(memory.count("DELETE")).toBe(0);
    expect(screen.getByText(LONG_NAME)).toBeOnTheScreen();
  });

  it("says why a removal failed and keeps the row", async () => {
    const memory = memoryApi(world());
    memory.queue("removeFollower", refused({ kind: "unreachable" }));
    await renderList(memory, "followers");
    await screen.findByText(RTL_NAME);
    await fireEvent.press(screen.getAllByRole("button", { name: en["people.remove"] })[0] as never);
    await fireEvent.press(
      within(screen.getByTestId("confirm")).getByRole("button", { name: en["people.remove"] }),
    );
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    expect(screen.getByText(LONG_NAME)).toBeOnTheScreen();
  });

  it("loads more accounts on request", async () => {
    const memory = memoryApi(world(), { pageSize: 2 });
    await renderList(memory, "followers");
    await screen.findByText(RTL_NAME);
    expect(screen.queryByText(en["people.noProfile"])).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: en["people.loadMore"] }));
    expect(await screen.findByText(en["people.noProfile"])).toBeOnTheScreen();
  });

  it("says why the list did not load and tries again", async () => {
    const memory = memoryApi(world());
    memory.queue("readPeople", refused({ kind: "server" }));
    await renderList(memory, "followers");
    expect(await screen.findByText(en["problem.server"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
    expect(await screen.findByText(LONG_NAME)).toBeOnTheScreen();
  });

  it("says who shows here when no one does, in German", async () => {
    await renderList(memoryApi(), "followers", { locale: "de" });
    expect(await screen.findByText(de["people.emptyTitle"])).toBeOnTheScreen();
    expect(screen.getByText(de["people.followersEmpty"])).toBeOnTheScreen();
    expect(screen.getByText("Neueste zuerst")).toBeOnTheScreen();
  });
});

describe("the following list", () => {
  it("lists the followed accounts and offers no removal", async () => {
    const memory = memoryApi(world());
    await renderList(memory, "following");
    expect(
      await screen.findByRole("heading", { name: en["people.followingTitle"] }),
    ).toBeOnTheScreen();
    expect(await screen.findByText(RTL_NAME)).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["people.remove"] })).toBeNull();
    expect(memory.requests[0]).toBe("GET /social/following");
  });

  it("names a followed project, says what it is, and leads to its page", async () => {
    const id = "e".repeat(32);
    const project = { description: "", members: [], invitations: [], isPublic: true };
    const memory = memoryApi({
      ...world(),
      following: [id, C],
      projects: new Map([[id, { ...project, name: "Night Shift" }]]),
    });
    await renderList(memory, "following");
    const row = await screen.findByRole("link", { name: /Night Shift.*Project, open the page/ });
    expect(screen.getByText(RTL_NAME)).toBeOnTheScreen();
    expect(screen.queryByText(en["people.noProfile"])).toBeNull();
    await fireEvent.press(row);
    expect(screen).toHavePathname(`/project-page/${id}`);
  });

  it.each([
    ["an account without a page", D, en["people.noProfile"]],
    ["a project whose page is gone", "e".repeat(32), en["people.project"]],
  ])("unfollows %s from its row, and says so", async (_, id, name) => {
    const gone = { name: "Night Shift", description: "", members: [], invitations: [] };
    const projects = new Map([["e".repeat(32), gone]]);
    const memory = memoryApi({ ...world(), following: [C, id], projects });
    await renderList(memory, "following");
    const moved = jest.spyOn(AccessibilityInfo, "sendAccessibilityEvent").mockClear();
    await fireEvent.press(await screen.findByRole("button", { name: en["follow.unfollow"] }));
    expect(await screen.findByTestId("announcements")).toHaveTextContent(
      `You no longer follow ${inSentence(name)}.`,
    );
    expect(memory.world.following).toEqual([C]);
    expect(screen.getByText(RTL_NAME)).toBeOnTheScreen();
    expect(screen.queryByTestId("follow-control")).toBeNull();
    expect(moved).toHaveBeenCalledTimes(1);
    moved.mockRestore();
  });

  const listReads = (memory: ReturnType<typeof memoryApi>) =>
    memory.requests.filter((request) => request === "GET /social/following").length;

  it("leaves out an account unfollowed on its page, without asking the hub", async () => {
    const memory = memoryApi(world());
    await renderList(memory, "following");
    await fireEvent.press(
      await screen.findByRole("link", {
        name: `${inSentence(RTL_NAME)}, @${inSentence("noa")}, open their page`,
      }),
    );
    await fireEvent.press(await screen.findByRole("button", { name: en["follow.unfollow"] }));
    await screen.findByRole("button", { name: en["follow.follow"] });
    await fireEvent.press(screen.getByRole("button", { name: en["common.back"] }));
    expect(await screen.findByText(en["people.emptyTitle"])).toBeOnTheScreen();
    expect(screen.queryByText(RTL_NAME)).toBeNull();
    expect(listReads(memory)).toBe(1);
  });

  it("reads the list again after a follow on a page opened from it", async () => {
    const memory = memoryApi(world());
    await renderList(memory, "following");
    await fireEvent.press(
      await screen.findByRole("link", {
        name: `${inSentence(RTL_NAME)}, @${inSentence("noa")}, open their page`,
      }),
    );
    await fireEvent.press(await screen.findByRole("button", { name: en["follow.unfollow"] }));
    await fireEvent.press(await screen.findByRole("button", { name: en["follow.follow"] }));
    await screen.findByRole("button", { name: en["follow.unfollow"] });
    await fireEvent.press(screen.getByRole("button", { name: en["common.back"] }));
    expect(await screen.findByText(RTL_NAME)).toBeOnTheScreen();
    expect(listReads(memory)).toBe(2);
  });
});
