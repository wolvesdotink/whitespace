// A screen that is not in front fetches no image, whatever its list says
// is on screen: expo-router keeps a screen mounted under the one that
// covers it, and the person cannot see what it would fetch. Coming to the
// front starts the downloads; going behind again stops them.

import { act, fireEvent, screen } from "expo-router/testing-library";
import { FeedScreen } from "../feed/FeedScreen";
import type { ImageRead } from "../images/read";
import { imagePost, memoryApi, photo, profileOf } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

/** Whether the feed is the screen in front, as expo-router would say. */
const mockFocus = { value: false, listeners: new Set<() => void>() };
jest.mock("expo-router", () => {
  const { useSyncExternalStore } = jest.requireActual<typeof import("react")>("react");
  return {
    ...jest.requireActual("expo-router"),
    useIsFocused: () =>
      useSyncExternalStore(
        (listener: () => void) => {
          mockFocus.listeners.add(listener);
          return () => mockFocus.listeners.delete(listener);
        },
        () => mockFocus.value,
      ),
  };
});

async function focus(value: boolean) {
  mockFocus.value = value;
  await act(async () => {
    for (const listener of mockFocus.listeners) listener();
  });
}

const B = "b".repeat(32);

it("fetches nothing on a screen behind another, starts once it is in front and stops behind again", async () => {
  let signal: AbortSignal | undefined;
  const memory = memoryApi({
    profiles: new Map([[B, profileOf(B, "walker", "Walker")]]),
    posts: new Map([[B, [imagePost("p0", B, ["Post 0.", photo("c0")], 1_800_000_000)]]]),
    following: [B],
    images: new Map([
      [
        "c0",
        (stop: AbortSignal) => {
          signal = stop;
          return new Promise<ImageRead>(() => {});
        },
      ],
    ]),
  });
  await renderScreens(memory.api, { index: () => <FeedScreen api={memory.api} /> });
  await screen.findByText("Post 0.");
  const report = () =>
    fireEvent(screen.getByTestId("home-feed"), "viewableItemsChanged", {
      viewableItems: [{ index: 0 }],
      changed: [],
    });
  await report();
  const fetched = () => memory.requests.filter((r) => r.startsWith("GET /v1/objects/"));
  expect(fetched()).toEqual([]);

  await focus(true);
  expect(fetched()).toEqual(["GET /v1/objects/c0"]);
  expect(signal?.aborted).toBe(false);

  await focus(false);
  expect(signal?.aborted).toBe(true);
});
