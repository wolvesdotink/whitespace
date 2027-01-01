// Runs the feed with react-native-web in a DOM. A browser opens a link on
// Enter only when it is an anchor with an address, so the byline must be one.

import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { ExpoRoot } from "expo-router";
import { getMockContext } from "expo-router/build/testing-library/mock-config";
import { act, type ComponentType, type ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { Text } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { FeedScreen } from "../feed/FeedScreen";
import { isolate } from "../i18n/isolate";
import { Timeline } from "../page/Timeline";
import type { Post } from "../session/controller";
import { imagePost, memoryApi, profileOf, textPost } from "../testing/memoryApi";
import { PHONE } from "../testing/screens";

// The package has no @types/react-dom, so this names the two calls it uses.
type Root = { render: (node: ReactNode) => void; unmount: () => void };
const { createRoot } = jest.requireActual("react-dom/client") as {
  createRoot: (container: Element) => Root;
};

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const en = MESSAGES.en;
const ADA = "a".repeat(32);

let root: Root | null = null;
let container: HTMLElement | null = null;

afterEach(async () => {
  await act(async () => root?.unmount());
  container?.remove();
  root = null;
  container = null;
});

function wrap(Screen: ComponentType): ComponentType {
  return () => (
    <SafeAreaProvider initialMetrics={PHONE}>
      <IntlProvider locale="en" messages={en}>
        <ThemeProvider>
          <Screen />
        </ThemeProvider>
      </IntlProvider>
    </SafeAreaProvider>
  );
}

/** The element with the accessible name `label`, once the screen shows it. */
async function findByLabel(label: string): Promise<HTMLElement> {
  // Each round lets the memory API's answers and the renders they cause settle.
  for (let round = 0; round < 20; round += 1) {
    const found = document.querySelector<HTMLElement>(`[aria-label="${label}"]`);
    if (found !== null) return found;
    await act(async () => {});
  }
  throw new Error(`Nothing is named ${label}`);
}

/** Renders the feed with `posts`, two to a page, by Ada, whom the person follows. */
async function renderFeed(...posts: Post[]) {
  const memory = memoryApi(
    {
      profiles: new Map([[ADA, profileOf(ADA, "ada", "Ada")]]),
      posts: new Map([[ADA, posts]]),
      following: [ADA],
    },
    { pageSize: 2 },
  );
  await renderPage(() => <FeedScreen api={memory.api} />);
  return memory;
}

async function renderPage(Screen: ComponentType): Promise<void> {
  process.env.EXPO_ROUTER_IMPORT_MODE = "sync";
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  const routes = {
    index: wrap(Screen),
    "u/[handle]": () => <Text>page</Text>,
  };
  await act(async () => root?.render(<ExpoRoot context={getMockContext(routes)} location="/" />));
}

it("makes the byline an anchor with the author's page as its address", async () => {
  await renderFeed(textPost("a1", ADA, "Morning light.", 1_800_000_300));
  const byline = await findByLabel(
    en["feed.openAuthor"].replace("{name}", isolate("Ada")).replace("{handle}", isolate("ada")),
  );
  expect(byline.tagName).toBe("A");
  expect(byline.getAttribute("href")).toBe(`/u/ada?account=${ADA}`);
});

it("says in a post's name and between its texts that a part needs a newer version", async () => {
  const parts = ["Before.", { kind: "unsupported" }, "After."] as const;
  await renderFeed(imagePost("a1", ADA, parts, 1_800_000_300));
  const missing = en["timeline.unsupported"];
  const article = await findByLabel(`Ada, Before., ${missing}`);
  expect(article.getAttribute("role")).toBe("article");
  expect(article.textContent).toContain(`Before.${missing}After.`);
});

function Faulty(): never {
  throw new Error("broken");
}

it("puts a sentence in the place of an entry that cannot be drawn, without its name, and shows the others", async () => {
  jest.spyOn(console, "error").mockImplementation(() => {});
  const date = { text: "1 Dec", spoken: "1 Dec 2026" };
  const entry = { kind: "text", date, cameBack: null, byline: { name: "Ada" } } as const;
  const items = [
    { ...entry, id: "a", text: "Hidden.", menu: <Faulty /> },
    { ...entry, id: "b", text: "Still here." },
  ];
  const texts = { rule: "", label: "Posts", readMore: "", showLess: "", testID: "timeline" };
  await renderPage(() => (
    <Timeline
      {...texts}
      header={<Text>header</Text>}
      items={items}
      status={{ kind: "ready" }}
      more={{ kind: "end" }}
    />
  ));
  expect((await findByLabel("Ada, Still here.")).textContent).toContain("Still here.");
  const [failed] = document.querySelectorAll('[role="article"]');
  expect(failed?.textContent).toBe(en["drawingError.entry"]);
  expect(failed?.getAttribute("aria-label")).toBeNull();
});

const UNSUPPORTED = { kind: "unsupported" } as const;
const LABELLED = { paidPartnership: true };
it.each([
  ["text", textPost("a1", ADA, "Morning light.", 1_800_000_300), "Morning light.", LABELLED],
  [
    "nothing it can show",
    imagePost("a1", ADA, [UNSUPPORTED], 1),
    en["timeline.unsupported"],
    LABELLED,
  ],
  [
    "text without its author's label",
    textPost("a1", ADA, "Morning light.", 1_800_000_300),
    "Morning light.",
    { markedAsAd: true } as const,
  ],
])(
  "says in the name and before the content of a post of %s whose word it is that this is advertising",
  async (_, post, content, says) => {
    await renderFeed({ ...post, ...says });
    const label = en[says === LABELLED ? "advertising.label" : "advertising.marked"];
    const article = await findByLabel(`Ada, ${label}, ${content}`);
    const words = article.textContent ?? "";
    const places = ["ada", label, content].map((part) => words.indexOf(part));
    expect(places).not.toContain(-1);
    expect(places).toEqual([...places].sort((a, b) => a - b));
  },
);

it("names who paid in the label, in the name of the post and as one link to their page", async () => {
  const paidBy = { id: "c".repeat(32), name: "Studio North" };
  await renderFeed({
    ...textPost("a1", ADA, "Morning light.", 1_800_000_300),
    ...LABELLED,
    paidBy,
  });
  const label = en["advertising.paidBy"].replace("{name}", isolate(paidBy.name));
  const article = await findByLabel(`Ada, ${label}, Morning light.`);
  const links = [...article.querySelectorAll("a")].filter((a) => a.textContent === label);
  expect(links.map((a) => a.getAttribute("href"))).toEqual([`/organisation-page/${paidBy.id}`]);
});

it("reads the mark after everything new to who moves by keys from post to post, which passes it", async () => {
  await renderFeed(textPost("a1", ADA, "Morning light.", 1_800_000_300));
  const article = await findByLabel("Ada, Morning light.");
  const described = article.getAttribute("aria-describedby") ?? "";
  expect(document.getElementById(described)?.textContent).toBe(en["feed.end"]);
});

it("moves focus to the first post of the next page after its button, also when it first failed", async () => {
  const memory = await renderFeed(
    textPost("a3", ADA, "Third.", 1_800_000_300),
    textPost("a2", ADA, "Second.", 1_800_000_200),
    textPost("a1", ADA, "First.", 1_800_000_100),
  );
  await findByLabel("Ada, Second.");
  const press = (name: string) =>
    act(async () => {
      const buttons = [...document.querySelectorAll<HTMLElement>('[role="button"], button')];
      const button = buttons.find(({ textContent }) => textContent === name);
      button?.focus();
      button?.click();
    });
  memory.queue("readFeed", { ok: false, problem: { kind: "server" } });
  await press(en["timeline.loadMore"]);
  await press(en["common.tryAgain"]);
  const oldest = await findByLabel("Ada, First.");
  expect(document.activeElement).toBe(oldest);
});
