import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { ExploreScreen } from "../explore/ExploreScreen";
import { isolate } from "../i18n/isolate";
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
  return <ExploreScreen api={currentApi} />;
}

async function renderSearch(w: Partial<World> = world(), look: Look = {}) {
  const memory = memoryApi(w, { pageSize: 2 });
  currentApi = memory.api;
  // Else the outcome of the search for organisations follows that for people.
  if (w.organisations === undefined)
    jest.spyOn(memory.api.organisations, "search").mockReturnValue(new Promise(() => {}));
  await renderScreens(
    memory.api,
    { index: SearchScreen, "organisation-page/[organisation]": () => null },
    "/",
    look,
  );
  return memory;
}

const field = () => screen.getByLabelText(en["search.label"]);
const searchButton = () => screen.getByRole("button", { name: en["search.go"] });
async function search(query: string) {
  await fireEvent.changeText(field(), query);
  await fireEvent.press(searchButton());
}

describe("the query", () => {
  it.each([
    ["one character", "a", en["search.error.tooShort"]],
    ["one character after the @", " @a ", en["search.error.tooShort"]],
    ["more than 100 characters", "a".repeat(101), en["search.error.malformed"]],
  ])("is refused at the field with %s, and typing clears the error", async (_, query, error) => {
    const memory = await renderSearch();
    await search(query);
    expect(screen.getByText(error)).toBeOnTheScreen();
    expect(memory.count("GET /profiles/search")).toBe(0);
    await fireEvent.changeText(field(), "ab");
    expect(screen.queryByText(error)).toBeNull();
  });

  it("counts code points, not UTF-16 units", async () => {
    const memory = await renderSearch();
    await search("\u{1F600}".repeat(60));
    expect(memory.count("GET /profiles/search")).toBe(1);
  });

  it("goes out on the keyboard's search key without its @, and not while typing", async () => {
    const memory = await renderSearch();
    await fireEvent.changeText(field(), "@ada");
    expect(memory.count("GET /profiles/search")).toBe(0);
    await fireEvent(field(), "submitEditing");
    await screen.findByTestId("search-results");
    expect(memory.requests.filter((request) => request.includes("/profiles/search"))).toEqual([
      "GET /profiles/search?q=ada&sort=newest",
    ]);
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
    expect(within(results).getAllByRole("link")[0]).toBeDefined();
  });

  it("leaves out blocked accounts", async () => {
    await renderSearch({ ...world(), blocked: [B] });
    await search("ada");
    const results = await screen.findByTestId("search-results");
    expect(within(results).queryByText("Ada Example")).toBeNull();
    expect(within(results).getByText("Ada Other")).toBeOnTheScreen();
  });

  it("says when nothing matched", async () => {
    await renderSearch();
    await search("ada");
    await screen.findByTestId("search-results");
    await search("zzz");
    expect(screen.queryByTestId("search-results")).toBeNull();
    expect(await screen.findByTestId("search-empty")).toBeOnTheScreen();
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["search.emptyAnnounce"]);
  });

  it("loads more and says the list ends", async () => {
    await renderSearch();
    await search("ada");
    await screen.findByTestId("search-results");
    await fireEvent.press(screen.getByRole("button", { name: en["search.showMore"] }));
    expect(await screen.findByTestId("search-end")).toBeOnTheScreen();
    expect(within(screen.getByTestId("search-results")).getByText("Ada Third")).toBeOnTheScreen();
  });
});

describe("organisations", () => {
  it("stand in a section of their own, lead to the public page, and stay when the order changes", async () => {
    const page = { name: "Adagio", description: "", members: [], invitations: [] };
    const website = "https://adagio.example";
    const memory = await renderSearch({
      ...world(),
      organisations: new Map([
        [E, { ...page, website, verifiedAt: 1 }],
        [D, { ...page, name: "Adagio Two" }],
      ]),
    });
    await search("ada");
    const name = en["organisationSearch.open"]
      .replace("{name}", isolate("Adagio"))
      .replace("{website}", isolate(website));
    expect(await screen.findByRole("link", { name })).toBeOnTheScreen();
    expect(screen.queryByText(/Adagio Two/)).toBeNull();
    expect(within(screen.getByTestId("search-results")).queryByText(/Adagio/)).toBeNull();
    const heard = screen.getByTestId("announcements");
    expect(heard).toHaveTextContent(en["organisationSearch.announce"]);
    await fireEvent.press(screen.getByRole("button", { name: en["search.sortHandle"] }));
    await screen.findByTestId("search-results");
    expect(memory.count("GET /organisations/search")).toBe(1);
    const asked = jest.spyOn(memory.api.organisations, "search");
    memory.queue("searchOrganisations", { ok: false, problem: { kind: "query_too_short" } });
    await fireEvent.press(searchButton());
    expect(await screen.findByText(en["search.error.tooShort"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
    await fireEvent.press(searchButton());
    expect(asked.mock.calls[0]?.[2].aborted).toBe(true);
    await fireEvent.press(await screen.findByRole("link", { name }));
    expect(screen).toHavePathname(`/organisation-page/${E}`);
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
  it.each([
    ["query_too_short", en["search.error.tooShort"]],
    ["search_malformed", en["search.error.malformed"]],
  ] as const)("shows the hub's %s at the field until the person types", async (kind, sentence) => {
    const memory = await renderSearch();
    memory.queue("searchProfiles", { ok: false, problem: { kind } });
    await search("ab");
    expect(screen.getByText(sentence)).toBeOnTheScreen();
    expect(screen.queryByTestId("search-error")).toBeNull();
    expect(screen.getByText(en["explore.heading"])).toBeOnTheScreen();
    await fireEvent.changeText(field(), "abc");
    expect(screen.queryByText(sentence)).toBeNull();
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
    const slow = deferred<{ ok: true; value: { profiles: never[]; nextCursor: null } }>();
    memory.queue("searchProfiles", slow.promise);
    await search("first query");
    // The second search goes out by Enter while the first still runs.
    await fireEvent.changeText(field(), "ada");
    await fireEvent(field(), "submitEditing");
    await waitFor(() => expect(screen.getByTestId("search-results")).toBeOnTheScreen());
    await act(async () => slow.resolve({ ok: true, value: { profiles: [], nextCursor: null } }));
    expect(within(screen.getByTestId("search-results")).getByText("Ada Example")).toBeOnTheScreen();
    expect(screen.queryByTestId("search-empty")).toBeNull();
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["search.resultsAnnounce"]);
    expect(screen.getByRole("button", { name: en["search.showMore"] })).toBeOnTheScreen();
  });

  it("ends the search in flight on a submit the app refuses, and shows no problem for it", async () => {
    const memory = await renderSearch();
    const slow = deferred<{ ok: false; problem: { kind: "unreachable" } }>();
    memory.queue("searchProfiles", slow.promise);
    await search("first query");
    await fireEvent.changeText(field(), "a");
    await fireEvent(field(), "submitEditing");
    expect(screen.getByText(en["search.error.tooShort"])).toBeOnTheScreen();
    expect(screen.queryByTestId("search-loading")).toBeNull();
    // An aborted request comes back as a failed one.
    await act(async () => slow.resolve({ ok: false, problem: { kind: "unreachable" } }));
    expect(screen.queryByTestId("search-error")).toBeNull();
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
