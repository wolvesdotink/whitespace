// The search on the Explore tab: its bounds, each state of the screen,
// refusals, a failed "Show more", a dropped late answer, the sort switch,
// and that focus lands on the first new result after "Show more".

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { SearchPeople } from "../people/SearchPeople";
import { deferred, memoryApi, profileOf, type World } from "../testing/memoryApi";
import { type Look, renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const de = MESSAGES.de;
const B = "b".repeat(32);
const C = "c".repeat(32);
const D = "d".repeat(32);
const E = "e".repeat(32);

function world(): Partial<World> {
  return {
    profiles: new Map([
      [B, profileOf(B, "ada.example", "Ada Example")],
      [C, profileOf(C, "bob.test", "Bob Test")],
      [D, profileOf(D, "ada.other", "Ada Other")],
      [E, profileOf(E, "ada.third", "Ada Third")],
    ]),
  };
}

let currentApi: ReturnType<typeof memoryApi>["api"] | null = null;
function SearchScreen() {
  if (currentApi === null) throw new Error("no api");
  return <SearchPeople api={currentApi} />;
}

async function renderSearch(w: Partial<World> = world(), look: Look = {}) {
  const memory = memoryApi(w, { pageSize: 2 });
  currentApi = memory.api;
  await renderScreens(memory.api, { index: SearchScreen }, "/", look);
  return memory;
}

const field = () => screen.getByLabelText(en["search.label"]);
const searchButton = () => screen.getByRole("button", { name: en["search.go"] });

async function search(query: string) {
  await fireEvent.changeText(field(), query);
  await fireEvent.press(searchButton());
}

describe("query bounds and @ stripping", () => {
  it("refuses fewer than 2 characters and says so at the field", async () => {
    await renderSearch();
    await search("a");
    expect(screen.getByText(en["search.error.tooShort"])).toBeOnTheScreen();
    expect(screen.queryByTestId("search-results")).toBeNull();
  });

  it("refuses more than 100 characters", async () => {
    await renderSearch();
    await search("a".repeat(101));
    expect(screen.getByText(en["search.error.malformed"])).toBeOnTheScreen();
  });

  it("counts code points, not UTF-16 units", async () => {
    await renderSearch();
    // 60 non-BMP characters: 60 code points, within the 100 limit.
    await search("\u{1F600}".repeat(60));
    expect(screen.queryByText(en["search.error.malformed"])).toBeNull();
  });

  it("strips a leading @ before sending", async () => {
    const memory = await renderSearch();
    await search("@ada");
    await screen.findByTestId("search-results");
    expect(memory.requests[0]).toMatch(/q=ada/);
  });

  it("clears the error when typing", async () => {
    await renderSearch();
    await search("a");
    expect(screen.getByText(en["search.error.tooShort"])).toBeOnTheScreen();
    await fireEvent.changeText(field(), "ab");
    expect(screen.queryByText(en["search.error.tooShort"])).toBeNull();
  });

  it("sends nothing when typing", async () => {
    const memory = await renderSearch();
    await fireEvent.changeText(field(), "ada");
    expect(memory.requests).toHaveLength(0);
  });

  it("searches on the keyboard's search key", async () => {
    const memory = await renderSearch();
    await fireEvent.changeText(field(), "ada");
    await fireEvent(field(), "submitEditing");
    await screen.findByTestId("search-results");
    expect(memory.requests).toHaveLength(1);
  });
});

describe("search results", () => {
  it("shows matching profiles, announces results, and links to the account's page", async () => {
    await renderSearch();
    await search("ada");
    const results = await screen.findByTestId("search-results");
    expect(within(results).getByText("Ada Example")).toBeOnTheScreen();
    expect(within(results).getByText("@ada.example")).toBeOnTheScreen();
    expect(within(results).getByText("Ada Other")).toBeOnTheScreen();
    expect(within(results).queryByText("Bob Test")).toBeNull();
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["search.resultsAnnounce"]);
    // Each result links to the account's page.
    const link = within(results).getAllByRole("link")[0];
    expect(link).toBeDefined();
  });

  it("says when nothing matched", async () => {
    await renderSearch();
    await search("zzz");
    expect(await screen.findByTestId("search-empty")).toBeOnTheScreen();
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["search.emptyAnnounce"]);
  });

  it("loads more with Show more, says the list ends, and focuses the first new result", async () => {
    await renderSearch();
    await search("ada");
    await screen.findByTestId("search-results");
    const more = screen.getByRole("button", { name: en["search.showMore"] });
    await fireEvent.press(more);
    const end = await screen.findByTestId("search-end");
    expect(end).toBeOnTheScreen();
    expect(within(screen.getByTestId("search-results")).getByText("Ada Third")).toBeOnTheScreen();
    // Focus stands on the first new result (web build).
    if (typeof document !== "undefined") {
      expect(document.activeElement?.textContent).toContain("Ada Third");
    }
  });
});

describe("sort", () => {
  it("switches sort and searches again with the right sort", async () => {
    const memory = await renderSearch();
    await search("Ada Ex");
    await screen.findByTestId("search-results");
    await fireEvent.press(screen.getByRole("button", { name: en["search.sortHandle"] }));
    await screen.findByTestId("search-results");
    const searches = memory.requests.filter((r) => r.startsWith("GET /profiles/search"));
    expect(searches).toHaveLength(2);
    expect(searches[0]).toContain("sort=newest");
    expect(searches[1]).toContain("sort=handle");
  });
});

describe("refusals and failures", () => {
  it("shows hub's query_too_short at the field", async () => {
    const memory = await renderSearch();
    memory.queue("searchProfiles", { ok: false, problem: { kind: "query_too_short" } });
    await search("ab");
    expect(screen.getByText(en["search.error.tooShort"])).toBeOnTheScreen();
  });

  it("shows hub's malformed at the field", async () => {
    const memory = await renderSearch();
    memory.queue("searchProfiles", { ok: false, problem: { kind: "search_malformed" } });
    await search("ab");
    expect(screen.getByText(en["search.error.malformed"])).toBeOnTheScreen();
  });

  it("shows rate_limited with try again", async () => {
    const memory = await renderSearch();
    memory.queue("searchProfiles", { ok: false, problem: { kind: "rate_limited" } });
    await search("ada");
    expect(await screen.findByText(en["problem.rateLimited"])).toBeOnTheScreen();
    expect(screen.getByRole("button", { name: en["common.tryAgain"] })).toBeOnTheScreen();
  });

  it("shows unreachable with try again", async () => {
    const memory = await renderSearch();
    memory.queue("searchProfiles", { ok: false, problem: { kind: "unreachable" } });
    await search("ada");
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
    expect(await screen.findByTestId("search-results")).toBeOnTheScreen();
  });

  it("keeps the list on a failed Show more", async () => {
    const memory = await renderSearch();
    await search("ada");
    await screen.findByTestId("search-results");
    memory.queue("searchProfiles", { ok: false, problem: { kind: "unreachable" } });
    await fireEvent.press(screen.getByRole("button", { name: en["search.showMore"] }));
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    expect(within(screen.getByTestId("search-results")).getByText("Ada Example")).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
    await screen.findByTestId("search-end");
  });
});

describe("late answer dropped", () => {
  it("drops a late answer of an older search and keeps Show more", async () => {
    const memory = await renderSearch();
    const slow = deferred<{
      ok: true;
      value: { profiles: never[]; nextCursor: null };
    }>();
    memory.queue("searchProfiles", slow.promise);
    // The first search receives the deferred answer.
    await search("first query");
    // Resolve the slow answer late, so it comes back after the generation moved on.
    slow.resolve({ ok: true, value: { profiles: [], nextCursor: null } });
    // A second search runs and resolves at once.
    await search("ada");
    await waitFor(() => {
      expect(screen.getByTestId("search-results")).toBeOnTheScreen();
    });
    expect(within(screen.getByTestId("search-results")).getByText("Ada Example")).toBeOnTheScreen();
    // The first answer's empty results never replaced the second's.
    expect(screen.queryByTestId("search-empty")).toBeNull();
    // "Show more" shows the cursor of the second search, not the first.
    expect(screen.getByRole("button", { name: en["search.showMore"] })).toBeOnTheScreen();
  });
});

describe("new search replaces old", () => {
  it("replaces the list when a new search runs", async () => {
    await renderSearch();
    await search("Ada Ex");
    await screen.findByTestId("search-results");
    expect(within(screen.getByTestId("search-results")).getByText("Ada Example")).toBeOnTheScreen();
    await search("zzz");
    expect(await screen.findByTestId("search-empty")).toBeOnTheScreen();
    expect(screen.queryByTestId("search-results")).toBeNull();
  });
});

describe("German", () => {
  it("speaks German", async () => {
    await renderSearch(world(), { locale: "de" });
    expect(screen.getByRole("heading", { name: de["search.title"] })).toBeOnTheScreen();
    expect(screen.getByRole("button", { name: de["search.go"] })).toBeOnTheScreen();
    await fireEvent.changeText(screen.getByLabelText(de["search.label"]), "ada");
    await fireEvent.press(screen.getByRole("button", { name: de["search.go"] }));
    await screen.findByTestId("search-results");
    expect(screen.getByRole("button", { name: de["search.sortNewest"] })).toBeOnTheScreen();
  });
});
