// Runs with react-native-web in a DOM, so keys reach the checkbox as in a
// browser. A native checkbox toggles once per press of Space, also when the
// key is held, and does nothing on Enter.

import { act, type ReactNode, useState } from "react";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { Checkbox } from "../components/Checkbox";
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

function Controlled({
  onChange,
  disabled,
}: {
  onChange: (checked: boolean) => void;
  disabled: boolean;
}) {
  const [checked, setChecked] = useState(false);
  return (
    <Checkbox
      label="I saved it"
      checked={checked}
      onChange={(next) => {
        onChange(next);
        setChecked(next);
      }}
      disabled={disabled}
      hint="You need it later."
      testID="box"
    />
  );
}

async function show(disabled = false): Promise<{ onChange: jest.Mock; box: HTMLElement }> {
  const onChange = jest.fn();
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  await act(async () =>
    root?.render(
      <SafeAreaProvider initialMetrics={PHONE_METRICS}>
        <ThemeProvider>
          <Controlled onChange={onChange} disabled={disabled} />
        </ThemeProvider>
      </SafeAreaProvider>,
    ),
  );
  const box = document.querySelector<HTMLElement>('[data-testid="box"]');
  if (box === null) throw new Error("No checkbox");
  await act(async () => box.focus());
  return { onChange, box };
}

/** Dispatches a key event on the focused element. Returns whether its default was prevented. */
async function key(type: "keydown" | "keyup", value: string, repeat = false): Promise<boolean> {
  const target = document.activeElement ?? document.body;
  let prevented = false;
  await act(async () => {
    const event = new KeyboardEvent(type, { key: value, repeat, bubbles: true, cancelable: true });
    target.dispatchEvent(event);
    prevented = event.defaultPrevented;
  });
  return prevented;
}

describe("Checkbox on the web", () => {
  it("is a checkbox named by its label, with its state and its hint", async () => {
    const { box } = await show();
    expect(box.getAttribute("role")).toBe("checkbox");
    expect(box.getAttribute("aria-label")).toBe("I saved it");
    expect(box.getAttribute("aria-checked")).toBe("false");
    const hint = document.getElementById(box.getAttribute("aria-describedby") ?? "");
    expect(hint?.textContent).toBe("You need it later.");
  });

  it("toggles on Space and keeps the page from scrolling", async () => {
    const { onChange, box } = await show();
    expect(await key("keydown", " ")).toBe(true);
    await key("keyup", " ");
    expect(onChange.mock.calls).toEqual([[true]]);
    expect(box.getAttribute("aria-checked")).toBe("true");
    await key("keydown", " ");
    await key("keyup", " ");
    expect(onChange.mock.calls).toEqual([[true], [false]]);
    expect(box.getAttribute("aria-checked")).toBe("false");
  });

  it("toggles once while Space is held, and keeps the page from scrolling on every repeat", async () => {
    const { onChange, box } = await show();
    expect(await key("keydown", " ")).toBe(true);
    expect(await key("keydown", " ", true)).toBe(true);
    expect(await key("keydown", " ", true)).toBe(true);
    await key("keyup", " ");
    expect(onChange.mock.calls).toEqual([[true]]);
    expect(box.getAttribute("aria-checked")).toBe("true");
  });

  it("does nothing on Enter", async () => {
    const { onChange, box } = await show();
    await key("keydown", "Enter");
    await key("keyup", "Enter");
    expect(onChange).not.toHaveBeenCalled();
    expect(box.getAttribute("aria-checked")).toBe("false");
  });

  it("toggles on a click", async () => {
    const { onChange, box } = await show();
    await act(async () => box.click());
    expect(onChange.mock.calls).toEqual([[true]]);
  });

  it("takes no change when disabled, and says that it is", async () => {
    const { onChange, box } = await show(true);
    expect(box.getAttribute("aria-disabled")).toBe("true");
    await act(async () => box.click());
    await act(async () => {
      box.dispatchEvent(
        new KeyboardEvent("keydown", { key: " ", bubbles: true, cancelable: true }),
      );
    });
    expect(onChange).not.toHaveBeenCalled();
    expect(box.getAttribute("aria-checked")).toBe("false");
  });
});
