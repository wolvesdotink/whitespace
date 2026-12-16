// Runs with react-native-web in a DOM: the web build is the one with forms
// today, and react-native-web drops `accessibilityHint`, so the field must
// point at its hint and its error itself.

import { act, type ReactNode } from "react";
import { TextField } from "../components/TextField";
import { ThemeProvider } from "../theme/ThemeProvider";

jest.mock("../icons/Icon", () => ({ Icon: () => null }));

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

async function show(props: { hint?: string; error?: string }) {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  await act(async () =>
    root?.render(
      <ThemeProvider direction="ltr">
        <TextField label="Handle" value="" onChangeText={() => {}} testID="field" {...props} />
      </ThemeProvider>,
    ),
  );
  const input = document.querySelector<HTMLElement>('[data-testid="field"]');
  if (input === null) throw new Error("no input");
  return input;
}

/** The text of the elements an input's `aria-describedby` names, in order. */
function description(input: HTMLElement): string[] {
  const ids = input.getAttribute("aria-describedby")?.split(" ") ?? [];
  return ids.map((id) => document.getElementById(id)?.textContent ?? `missing ${id}`);
}

describe("a text field on the web", () => {
  it("points at its hint", async () => {
    const input = await show({ hint: "3 to 30 characters." });
    expect(description(input)).toEqual(["3 to 30 characters."]);
  });

  it("points at its error first, then its hint", async () => {
    const input = await show({ hint: "3 to 30 characters.", error: "Someone has it." });
    expect(input.getAttribute("aria-invalid")).toBe("true");
    expect(description(input)).toEqual(["Someone has it.", "3 to 30 characters."]);
  });

  it("names nothing without a hint or an error", async () => {
    const input = await show({});
    expect(input.hasAttribute("aria-describedby")).toBe(false);
  });
});
