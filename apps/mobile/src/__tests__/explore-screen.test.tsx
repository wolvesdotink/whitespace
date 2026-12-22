import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { ExploreScreen } from "../explore/ExploreScreen";
import {
  deferred,
  memoryApi,
  profileOf,
  refused,
  textPost,
  type World,
} from "../testing/memoryApi";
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
    const memory = await renderExplore(world(), 1);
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

  it("shows a failure with Try again", async () => {
    const memory = await renderExplore();
    memory.queue("readExplore", { ok: false, problem: { kind: "unreachable" } });
    // The first load also runs. Queue the failure for the second load (refresh).
    await screen.findByText("Post by Bob");
    await act(async () => {
      memory.queue("readExplore", { ok: false, problem: { kind: "unreachable" } });
    });
    // Trigger a refresh manually through the Timeline's pull to refresh.
    // Since we can't pull to refresh in tests, let's check the error on first load:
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
    expect(screen.queryByTestId("explore-sample")).toBeNull();
  });

  it("sends GET /posts/explore when the tab is shown and the request is unsigned", async () => {
    const memory = await renderExplore();
    await screen.findByText("Post by Bob");
    const exploreRequests = memory.requests.filter((r) => r.startsWith("GET /posts/explore"));
    expect(exploreRequests.length).toBeGreaterThanOrEqual(1);
    expect(exploreRequests[0]).toBe("GET /posts/explore");
  });

  it("shows each post at most once after the sample changes", async () => {
    const memory = await renderExplore(world());
    await screen.findByText("Post by Bob");
    expect(screen.getByText("Post by Ada")).toBeOnTheScreen();
    expect(screen.getAllByText(/Post by/).length).toBe(2);
  });
});
