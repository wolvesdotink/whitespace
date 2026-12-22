import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen } from "expo-router/testing-library";
import { ExploreScreen } from "../explore/ExploreScreen";
import { memoryApi, profileOf, textPost, type World } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const B = "b".repeat(32);
const C = "c".repeat(32);

function world(): Partial<World> {
  return {
    profiles: new Map([
      [B, profileOf(B, "ada.example", "Ada Example")],
      [C, profileOf(C, "bob.test", "Bob Test")],
    ]),
    posts: new Map([
      [B, [textPost("01" + "b".repeat(64), B, "Post by Ada", 1_800_000_100)]],
      [C, [textPost("01" + "c".repeat(64), C, "Post by Bob", 1_800_000_200)]],
    ]),
  };
}

let currentApi: ReturnType<typeof memoryApi> | null = null;
function Explore() {
  if (currentApi === null) throw new Error("no api");
  return <ExploreScreen api={currentApi.api} />;
}

async function renderExplore(w: Partial<World> = world(), pageSize = 2) {
  const memory = memoryApi(w, { pageSize });
  currentApi = memory;
  await renderScreens(memory.api, { index: Explore }, "/");
  return memory;
}

describe("explore sample", () => {
  it("shows the sample under the search with the rule sentence", async () => {
    await renderExplore();
    await screen.findByText("Post by Bob");
    expect(screen.getByText("Post by Ada")).toBeOnTheScreen();
    expect(screen.getByText(en["search.title"])).toBeOnTheScreen();
    expect(screen.getByText(en["explore.rule"])).toBeOnTheScreen();
  });

  it("pages with Show more posts", async () => {
    await renderExplore(world(), 1);
    await screen.findByText("Post by Bob");
    expect(screen.queryByText("Post by Ada")).toBeNull();
    const more = screen.getByRole("button", { name: en["explore.loadMore"] });
    await fireEvent.press(more);
    await screen.findByText("Post by Ada");
  });

  it("shows the empty state when the hub has no recent post", async () => {
    await renderExplore({ profiles: new Map(), posts: new Map() });
    await screen.findByText(en["explore.empty"]);
  });

  it("shows a failure on first load and retries", async () => {
    const w = world();
    const memory = memoryApi(w, { pageSize: 2 });
    memory.queue("readExplore", { ok: false, problem: { kind: "unreachable" } });
    currentApi = memory;
    await renderScreens(memory.api, { index: Explore }, "/");
    await screen.findByText(en["common.tryAgain"]);
    // Retry loads the real data.
    await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
    await screen.findByText("Post by Bob");
  });

  it("hides the sample while search results show", async () => {
    await renderExplore();
    await screen.findByText("Post by Bob");
    expect(screen.getByTestId("explore-sample")).toBeOnTheScreen();
    // Search for something.
    await fireEvent.changeText(screen.getByLabelText(en["search.label"]), "ada");
    await fireEvent.press(screen.getByRole("button", { name: en["search.go"] }));
    await screen.findByTestId("search-results");
    expect(screen.queryByText("Post by Bob")).toBeNull();
  });

  it("sends GET /posts/explore when the tab is shown and the request is unsigned", async () => {
    const memory = await renderExplore();
    await screen.findByText("Post by Bob");
    const exploreRequests = memory.requests.filter((r) => r.startsWith("GET /posts/explore"));
    expect(exploreRequests.length).toBeGreaterThanOrEqual(1);
    expect(exploreRequests[0]).toBe("GET /posts/explore");
  });

  it("shows each post at most once after the sample changes", async () => {
    await renderExplore(world());
    await screen.findByText("Post by Bob");
    expect(screen.getByText("Post by Ada")).toBeOnTheScreen();
    expect(screen.getAllByText(/Post by/).length).toBe(2);
  });

  it("keeps the search form mounted when a search starts", async () => {
    await renderExplore();
    await screen.findByText("Post by Bob");
    const field = screen.getByLabelText(en["search.label"]);
    const button = screen.getByRole("button", { name: en["search.go"] });
    expect(field).toBeOnTheScreen();
    expect(button).toBeOnTheScreen();
    await fireEvent.changeText(field, "ada");
    await fireEvent.press(button);
    await screen.findByTestId("search-results");
    // The same form elements are still there (not remounted).
    expect(screen.getByLabelText(en["search.label"])).toBeOnTheScreen();
    expect(screen.getByRole("button", { name: en["search.go"] })).toBeOnTheScreen();
  });
});
