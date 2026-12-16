// Runs with react-native-web in a DOM: what the browser's autofill reads
// from a field is its `autocomplete` attribute.

import { act, type ReactNode } from "react";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { TextField } from "../components/TextField";
import { PHONE_METRICS } from "../test-utils";
import { ThemeProvider } from "../theme/ThemeProvider";

// The icons are covered by the native tests. Their SVG package needs an asset
// registry that the web preset does not map.
jest.mock("../icons/Icon", () => ({ Icon: () => null }));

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

async function autocompleteOf(
  hint: "username-new" | "password-new" | "name",
): Promise<string | null> {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  await act(async () =>
    root?.render(
      <SafeAreaProvider initialMetrics={PHONE_METRICS}>
        <ThemeProvider>
          <TextField label="Handle" value="" onChangeText={() => {}} autoComplete={hint} />
        </ThemeProvider>
      </SafeAreaProvider>,
    ),
  );
  return container.querySelector("input")?.getAttribute("autocomplete") ?? null;
}

it("gives the web the web's token for Android's autofill hint of a new username", async () => {
  expect(await autocompleteOf("username-new")).toBe("username");
});

it("gives the web the web's token for Android's autofill hint of a new password", async () => {
  expect(await autocompleteOf("password-new")).toBe("new-password");
});

it("passes a token that both platforms share as it is", async () => {
  expect(await autocompleteOf("name")).toBe("name");
});
