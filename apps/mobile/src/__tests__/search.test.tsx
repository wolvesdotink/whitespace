import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { ExploreScreen } from "../explore/ExploreScreen";
import { isolate } from "../i18n/isolate";
import { deferred, memoryApi, profileOf, textPost, type World } from "../testing/memoryApi";
import { type Look, renderScreens, showRows, turnApp } from "../testing/screens";

jest.mock("../members/offered", () => ({ PROJECTS_OFFERED: true }));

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
  // Else the outcomes of the other searches follow that for people.
  if (w.organisations === undefined)
    jest.spyOn(memory.api.organisations, "search").mockReturnValue(new Promise(() => {}));
  if (w.projects === undefined)
    jest.spyOn(memory.api.projects, "search").mockReturnValue(new Promise(() => {}));
  if (w.posts === undefined)
    jest.spyOn(memory.api, "searchPosts").mockReturnValue(new Promise(() => {}));
  await renderScreens(
    memory.api,
    {
      index: SearchScreen,
      "organisation-page/[organisation]": () => null,
      "project-page/[project]": () => null,
    },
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

describe("projects", () => {
  it("stand with their descriptions in the order the person chooses, and lead to the public page", async () => {
    const project = { members: [], invitations: [], isPublic: true };
    const memory = await renderSearch({
      ...world(),
      projects: new Map([
        [D, { ...project, name: "Ada newer", description: "Bridges." }],
        [E, { ...project, name: "Ada older", description: "Tunnels." }],
        [C, { ...project, name: "Ada secret", description: "", isPublic: false }],
      ]),
    });
    await search("ada");
    const names = () =>
      screen.getAllByText(/^Ada (newer|older|secret)$/).map((n) => n.props["children"]);
    await screen.findByText("Bridges.");
    expect(names()).toEqual(["Ada newer", "Ada older"]);
    expect(screen.getByText(en["projectSearch.ruleNewest"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["projectSearch.sortOldest"] }));
    expect(await screen.findByText(en["projectSearch.ruleOldest"])).toBeOnTheScreen();
    expect(names()).toEqual(["Ada older", "Ada newer"]);
    expect(memory.count("GET /profiles/search")).toBe(1);
    await fireEvent.press(screen.getByRole("link", { name: /Ada older/ }));
    expect(screen).toHavePathname(`/project-page/${E}`);
  });
});

describe("posts", () => {
  const id = (letter: string) => `01${letter.repeat(64)}`;
  const posts = new Map(
    [B, C, D].map((author, at) => [
      author,
      [textPost(id(author.charAt(0)), author, `Fern ${at}`, 1_800_000_000 + at)],
    ]),
  );
  const shown = () => screen.queryAllByText(/^Fern \d$/).map((post) => post.props["children"]);

  it("stand in place of the sample in the order the person chooses, without those of blocked accounts", async () => {
    await renderSearch({ ...world(), posts, blocked: [D] });
    await search("fern");
    expect(await screen.findByText(en["postSearch.ruleNewest"])).toBeOnTheScreen();
    expect(screen.queryByText(en["explore.heading"])).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: en["explore.loadMore"] }));
    expect(await screen.findByText("Fern 0")).toBeOnTheScreen();
    expect(shown()).toEqual(["Fern 1", "Fern 0"]);
    await fireEvent.press(screen.getByRole("button", { name: en["postSearch.sortOldest"] }));
    expect(await screen.findByText(en["postSearch.ruleOldest"])).toBeOnTheScreen();
    expect(shown()).toEqual(["Fern 0", "Fern 1"]);
    await search("moss");
    expect(await screen.findByText(en["postSearch.empty"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["postSearch.sortOldest"] })).toBeNull();
  });

  it("send no signed request that names them, which would tell the hub who searched", async () => {
    const memory = await renderSearch({ ...world(), posts });
    const before = memory.requests.length;
    await search("fern");
    await screen.findByTestId("found-posts");
    expect(shown()).toEqual(["Fern 2", "Fern 1"]);
    await showRows("found-posts", 0, 1, { shown: 100, covers: 100, ms: 1000 });
    await turnApp("background");
    await turnApp("active");
    const unsigned = /^GET \/(profiles|posts\/search|projects\/search|organisations\/search)/;
    expect(memory.requests.slice(before).filter((sent) => !unsigned.test(sent))).toEqual([]);
    expect(screen.queryByRole("button", { name: en["like.toggle"] })).toBeNull();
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
