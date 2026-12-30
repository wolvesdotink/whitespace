import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { ExploreScreen } from "../explore/ExploreScreen";
import { storesFor } from "../state/accountStores";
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
  it("shows the sample under the search with its rule in short, and in full on a press", async () => {
    await renderExplore();
    await screen.findByText("Post by Bob");
    expect(screen.getByText("Post by Ada")).toBeOnTheScreen();
    expect(screen.getByText(en["search.title"])).toBeOnTheScreen();
    expect(screen.getByText(en["explore.ruleShort"])).toBeOnTheScreen();
    expect(screen.queryByText(en["explore.rule"])).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: en["explore.ruleShort"] }));
    expect(screen.getByText(en["explore.rule"])).toBeOnTheScreen();
  });

  it("shows the empty state when the hub has no recent post", async () => {
    await renderExplore({ profiles: new Map(), posts: new Map() });
    await screen.findByText(en["explore.empty"]);
    expect(screen.getByRole("button", { name: en["timeline.emptyAction"] })).toBeOnTheScreen();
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

  it("leaves out blocked accounts, past a page of only them, and one blocked while it shows", async () => {
    const D = "d".repeat(32);
    const posts = new Map(world().posts).set(D, [
      textPost(`01${"d".repeat(64)}`, D, "Post by Dee", 1_700_000_000),
    ]);
    const memory = await renderExplore({ ...world(), posts, blocked: [C] }, 1);
    expect(await screen.findByText("Post by Ada")).toBeOnTheScreen();
    expect(screen.queryByText("Post by Bob")).toBeNull();
    await act(async () => {
      await storesFor(memory.api).blockStore.change(B, true);
    });
    expect(await screen.findByText("Post by Dee")).toBeOnTheScreen();
    expect(screen.queryByText("Post by Ada")).toBeNull();
  });

  it("shows no post while the blocked accounts are not known, and a retry reads them", async () => {
    const memory = memoryApi({ ...world(), blocked: [C] });
    memory.queue("readBlocks", { ok: false, problem: { kind: "unreachable" } });
    currentApi = memory;
    await renderScreens(memory.api, { index: Explore }, "/");
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    expect(screen.queryByText(/Post by/)).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
    expect(await screen.findByText("Post by Ada")).toBeOnTheScreen();
    expect(screen.queryByText("Post by Bob")).toBeNull();
  });

  it("deduplicates when a later page repeats a post id", async () => {
    const D = "d".repeat(32);
    const w: Partial<World> = {
      profiles: new Map([
        [B, profileOf(B, "ada.example", "Ada Example")],
        [C, profileOf(C, "bob.test", "Bob Test")],
        [D, profileOf(D, "cora.test", "Cora Test")],
      ]),
      posts: new Map([
        [B, [textPost("01" + "b".repeat(64), B, "Post by Ada", 1_800_000_100)]],
        [C, [textPost("01" + "c".repeat(64), C, "Post by Bob", 1_800_000_200)]],
        [D, [textPost("01" + "d".repeat(64), D, "Post by Cora", 1_800_000_300)]],
      ]),
    };
    const memory = await renderExplore(w, 2);
    await screen.findByText("Post by Cora");
    expect(screen.getByText("Post by Bob")).toBeOnTheScreen();
    // The second page repeats Bob's post and adds Ada's.
    memory.queue("readExplore", {
      ok: true,
      value: {
        posts: [
          textPost("01" + "c".repeat(64), C, "Post by Bob", 1_800_000_200),
          textPost("01" + "b".repeat(64), B, "Post by Ada", 1_800_000_100),
        ],
        nextCursor: null,
      },
    });
    await fireEvent.press(screen.getByRole("button", { name: en["explore.loadMore"] }));
    await screen.findByText("Post by Ada");
    expect(screen.getAllByText(/Post by/).length).toBe(3);
  });

  it("clears the search when the field is emptied, restoring the sample without a new request", async () => {
    const memory = await renderExplore();
    await screen.findByText("Post by Bob");
    const before = memory.requests.filter((r) => r.startsWith("GET /posts/explore")).length;
    await fireEvent.changeText(screen.getByLabelText(en["search.label"]), "ada");
    await fireEvent.press(screen.getByRole("button", { name: en["search.go"] }));
    await screen.findByTestId("search-results");
    expect(screen.queryByText("Post by Bob")).toBeNull();
    // Nobody can make a project public yet.
    expect(memory.count("GET /projects/search")).toBe(0);
    await fireEvent.changeText(screen.getByLabelText(en["search.label"]), "");
    expect(screen.getByText("Post by Bob")).toBeOnTheScreen();
    expect(memory.requests.filter((r) => r.startsWith("GET /posts/explore")).length).toBe(before);
  });
});
