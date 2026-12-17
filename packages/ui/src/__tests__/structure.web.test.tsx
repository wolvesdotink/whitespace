// Runs with react-native-web in a DOM, so it sees the elements a screen
// reader in a browser gets.

import { act, type ReactNode } from "react";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { List } from "../components/List";
import { Text } from "../components/Text";
import { PHONE_METRICS } from "../test-utils";
import { ThemeProvider } from "../theme/ThemeProvider";

// The package has no @types/react-dom, so this names the two calls it uses.
type Root = { render: (node: ReactNode) => void; unmount: () => void };
const { createRoot } = jest.requireActual("react-dom/client") as {
  createRoot: (container: Element) => Root;
};

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
let container: HTMLElement | null = null;

afterEach(async () => {
  await act(async () => root?.unmount());
  container?.remove();
  root = null;
  container = null;
});

async function show(node: ReactNode): Promise<HTMLElement> {
  const host = document.createElement("div");
  container = host;
  document.body.append(host);
  root = createRoot(host);
  await act(async () =>
    root?.render(
      <SafeAreaProvider initialMetrics={PHONE_METRICS}>
        <ThemeProvider>{node}</ThemeProvider>
      </SafeAreaProvider>,
    ),
  );
  return host;
}

describe("structure on the web", () => {
  it("renders a heading of each level as its element, and other text as no heading", async () => {
    const page = await show(
      <>
        <Text level={1}>Title</Text>
        <Text level={2}>Part</Text>
        <Text level={3}>Detail</Text>
        <Text>Body</Text>
      </>,
    );
    expect([...page.querySelectorAll("h1, h2, h3")].map((h) => [h.tagName, h.textContent])).toEqual(
      [
        ["H1", "Title"],
        ["H2", "Part"],
        ["H3", "Detail"],
      ],
    );
  });

  it("renders a list as ul and li, one item per text, with the bullets hidden", async () => {
    const page = await show(<List items={["One fact.", "Another fact."]} />);
    const items = [...page.querySelectorAll("ul > li")];
    expect(items).toHaveLength(2);
    for (const [index, item] of items.entries()) {
      const visible = [...item.querySelectorAll("*")]
        .filter((node) => node.closest('[aria-hidden="true"]') === null)
        .map((node) => (node.children.length === 0 ? node.textContent : ""))
        .join("");
      expect(visible).toBe(["One fact.", "Another fact."][index]);
    }
  });
});
