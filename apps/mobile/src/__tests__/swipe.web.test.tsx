// Swipes with react-native-web in a DOM, where the browser has a say: it
// clicks where a mouse lets go, and a slider has no part in the responder
// system.

import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { act, type ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { View } from "react-native";
import { useSwipe } from "../components/swipe";
import { endStores, storesFor } from "../state/accountStores";
import { StoryFrame } from "../stories/StoryFrame";
import { memoryApi } from "../testing/memoryApi";

// The package has no @types/react-dom, so this names the two calls it uses.
type Root = { render: (node: ReactNode) => void; unmount: () => void };
const { createRoot } = jest.requireActual("react-dom/client") as {
  createRoot: (container: Element) => Root;
};

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** Presses the mouse on what `selector` names, moves it by `dx` and lets go, as a browser reports it. */
async function drag(selector: string, dx: number) {
  const on = document.querySelector(selector);
  if (on === null) throw new Error(`no ${selector}`);
  let time = 1000;
  const send = (type: string, clientX: number, target: Element = on) => {
    const event = new MouseEvent(type, { bubbles: true, buttons: 1, clientX });
    // React Native leaves out a move with the time stamp of the one before.
    time += 16;
    Object.defineProperty(event, "timeStamp", { value: time });
    target.dispatchEvent(event);
  };
  await act(async () => {
    send("mousedown", 200);
    // The pointer leaves the box of a slider as it moves.
    const under = on.parentElement ?? on;
    send("mousemove", 200 + dx / 2, under);
    send("mousemove", 200 + dx, under);
    send("mouseup", 200 + dx, under);
    send("click", 200 + dx);
  });
}

async function show(page: ReactNode): Promise<() => Promise<void>> {
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  await act(async () => root.render(page));
  return async () => {
    await act(async () => root.unmount());
    container.remove();
  };
}

function Slider({ onTurn }: { onTurn: () => void }) {
  const { panHandlers } = useSwipe({ onTurn }, false);
  return (
    <View {...panHandlers}>
      <input type="range" />
    </View>
  );
}

it("leaves a slider its own moves", async () => {
  const onTurn = jest.fn();
  const end = await show(<Slider onTurn={onTurn} />);
  await drag("input", -150);
  expect(onTurn).not.toHaveBeenCalled();
  await end();
});

it("takes the click after a swipe on a story for no tap", async () => {
  const onStep = jest.fn();
  const { api } = memoryApi();
  const end = await show(
    <IntlProvider locale="en" messages={MESSAGES.en}>
      <ThemeProvider>
        <StoryFrame
          content={{ kind: "text", text: "Fog over the bay." }}
          caption=""
          label="Story"
          marks={{ paidPartnership: false, cameBackAt: null }}
          onStep={onStep}
          store={storesFor(api).images}
        />
      </ThemeProvider>
    </IntlProvider>,
  );
  const words = '[data-testid="story-swipe"] [tabindex="-1"]';
  await drag(words, -150);
  expect(onStep.mock.calls).toEqual([[1]]);
  await drag(words, 0);
  expect(onStep).toHaveBeenCalledTimes(2);
  await end();
  endStores(api);
});
