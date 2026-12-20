// The composer with react-native-web in a DOM, for what only the web build
// does: the browser's file picker, focus after a photo moves or leaves, and
// the question before the tab closes while a post is on its way.

import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { ExpoRoot } from "expo-router";
import { getMockContext } from "expo-router/build/testing-library/mock-config";
import { act, type ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { ComposeScreen } from "../compose/ComposeScreen";
import { UnloadGuard } from "../compose/UnloadGuard";
import type { PhotoPrep } from "../photos/prepare";
import { webPickPhotos } from "../photos/webPhotos";
import type { AccountApi, PhotoKit } from "../session/controller";
import { endStores, storesFor } from "../state/accountStores";
import { memoryApi, type PublishStep } from "../testing/memoryApi";
import { PHONE } from "../testing/screens";

// The package has no @types/react-dom, so this names the two calls it uses.
type Root = { render: (node: ReactNode) => void; unmount: () => void };
const { createRoot } = jest.requireActual("react-dom/client") as {
  createRoot: (container: Element) => Root;
};

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const en = MESSAGES.en;

let root: Root | null = null;
let container: HTMLElement | null = null;
let shown: AccountApi | null = null;

afterEach(async () => {
  await act(async () => root?.unmount());
  container?.remove();
  if (shown !== null) endStores(shown);
  root = null;
  container = null;
  shown = null;
});

/** A kit whose picker answers two files and whose copies are ready at once. */
function quickKit(): PhotoKit {
  let made = 0;
  return {
    pick: async () => [
      { name: "a.png", blob: new Blob(["a"]) },
      { name: "b.png", blob: new Blob(["b"]) },
    ],
    prepare: async (): Promise<PhotoPrep> => {
      made += 1;
      return {
        ok: true,
        photo: {
          contentId: String(made).padStart(64, "0"),
          size: 4,
          mediaType: "image/jpeg",
          width: 40,
          height: 30,
          aspect: 5,
          blob: new Blob(["copy"]),
          uri: `memory-copy:${made}`,
          release: () => {},
        },
      };
    },
  };
}

async function show(memory: ReturnType<typeof memoryApi>) {
  shown = memory.api;
  process.env.EXPO_ROUTER_IMPORT_MODE = "sync";
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  const routes = {
    index: () => (
      <SafeAreaProvider initialMetrics={PHONE}>
        <IntlProvider locale="en" messages={en}>
          <ThemeProvider>
            <ComposeScreen api={memory.api} />
            <UnloadGuard api={memory.api} />
          </ThemeProvider>
        </IntlProvider>
      </SafeAreaProvider>
    ),
  };
  await act(async () => root?.render(<ExpoRoot context={getMockContext(routes)} location="/" />));
}

/** The button whose text is `name`, once the screen shows it. */
async function findButton(name: string, within: ParentNode = document): Promise<HTMLElement> {
  for (let round = 0; round < 20; round += 1) {
    const found = [...within.querySelectorAll<HTMLElement>('[role="button"]')].find(
      (element) => element.textContent === name,
    );
    if (found !== undefined) return found;
    await act(async () => {});
  }
  throw new Error(`No button ${name}`);
}

async function press(element: HTMLElement) {
  await act(async () => element.click());
  for (let round = 0; round < 10; round += 1) await act(async () => {});
}

describe("the browser's file picker", () => {
  it("offers the types the composer decodes, more than one at once, and answers the files", async () => {
    const picking = webPickPhotos();
    const input = document.querySelector<HTMLInputElement>('input[type="file"]');
    if (input === null) throw new Error("no input");
    expect(input.accept).toBe("image/jpeg,image/png,image/webp");
    expect(input.multiple).toBe(true);
    const files = [new File(["a"], "a.png"), new File(["b"], "b.jpg")];
    Object.defineProperty(input, "files", { value: files });
    input.dispatchEvent(new Event("change"));
    expect((await picking).map((file) => file.name)).toEqual(["a.png", "b.jpg"]);
    expect(document.querySelector('input[type="file"]')).toBeNull();
  });

  it("answers no files when the person cancels, and leaves no input behind", async () => {
    const picking = webPickPhotos();
    document.querySelector('input[type="file"]')?.dispatchEvent(new Event("cancel"));
    expect(await picking).toEqual([]);
    expect(document.querySelector('input[type="file"]')).toBeNull();
  });
});

describe("focus", () => {
  it("stays on the moved photo, and goes to Add photos after a removal", async () => {
    const memory = memoryApi({}, { photos: quickKit() });
    await show(memory);
    await press(await findButton(en["compose.addPhotos"]));
    const first = document.querySelector<HTMLElement>('[data-testid="compose-photo-1"]');
    if (first === null) throw new Error("no photo");
    await press(await findButton(en["compose.photo.later"], first));
    // The photo is last now: its "Move later" is gone, so "Move earlier" has focus.
    const moved = document.querySelector<HTMLElement>('[data-testid="compose-photo-2"]');
    expect(document.activeElement?.textContent).toBe(en["compose.photo.earlier"]);
    expect(moved?.contains(document.activeElement)).toBe(true);
    if (moved === null) throw new Error("no photo");
    await press(await findButton(en["compose.photo.remove"], moved));
    expect(document.activeElement?.textContent).toBe(en["compose.addMorePhotos"]);
  });

  it("gives focus back to Frame after a choice, and closes the choices on Escape", async () => {
    const memory = memoryApi({}, { photos: quickKit() });
    await show(memory);
    await press(await findButton(en["compose.addPhotos"]));
    const first = document.querySelector<HTMLElement>('[data-testid="compose-photo-1"]');
    if (first === null) throw new Error("no photo");
    const frame = await findButton(en["compose.photo.frame"], first);
    await press(frame);
    expect((await findButton("4:3", first)).getAttribute("aria-pressed")).toBe("true");
    expect((await findButton("1:1", first)).getAttribute("aria-pressed")).toBe("false");
    await press(await findButton("1:1", first));
    expect(document.activeElement).toBe(frame);

    await press(frame);
    const square = await findButton("4:3", first);
    square.focus();
    await act(async () => {
      square.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    });
    expect(document.querySelector('[data-testid="compose-frames-1"]')).toBeNull();
    expect(document.activeElement).toBe(frame);
  });

  it("closes the choices on Escape from Frame, and calls Frame expanded only while they show", async () => {
    // The first two copies are ready at once; the next waits for `ready`.
    const quick = quickKit();
    let made = 0;
    let ready = () => {};
    const held = new Promise<void>((resolve) => {
      ready = resolve;
    });
    const kit: PhotoKit = {
      pick: quick.pick,
      prepare: async (source, aspect) => {
        made += 1;
        if (made > 2) await held;
        return quick.prepare(source, aspect);
      },
    };
    const memory = memoryApi({}, { photos: kit });
    await show(memory);
    await press(await findButton(en["compose.addPhotos"]));
    const first = document.querySelector<HTMLElement>('[data-testid="compose-photo-1"]');
    if (first === null) throw new Error("no photo");
    const frame = await findButton(en["compose.photo.frame"], first);
    const choices = () => document.querySelector('[data-testid="compose-frames-1"]');

    await press(frame);
    expect(choices()).not.toBeNull();
    expect(frame.getAttribute("aria-expanded")).toBe("true");
    await act(async () => frame.focus());
    await act(async () => {
      frame.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    });
    expect(choices()).toBeNull();
    expect(frame.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(frame);

    // While the new copy is made, Frame opens nothing and says so.
    await press(frame);
    await press(await findButton("1:1", first));
    await press(frame);
    expect(choices()).toBeNull();
    expect(frame.getAttribute("aria-expanded")).toBe("false");
    ready();
    await findButton("1:1", first);
    expect(frame.getAttribute("aria-expanded")).toBe("true");
  });

  it("moves focus from a control that turns off and keeps it to the status sentence, and back once the control is on", async () => {
    // A DOM like this one keeps focus on an element that turns off, as some
    // browsers do; Chromium moves it to the page.
    const memory = memoryApi();
    let answer: (step: PublishStep) => void = () => {};
    memory.publishSteps(
      { kind: "retry", reason: "network", after: 3600 },
      new Promise<PublishStep>((resolve) => {
        answer = resolve;
      }),
    );
    await show(memory);
    await act(async () => storesFor(memory.api).draft.setText("Held on its way."));
    await press(await findButton(en["compose.post"]));
    const again = await findButton(en["compose.tryAgain"]);
    await act(async () => {
      again.focus();
      again.dispatchEvent(new KeyboardEvent("keydown", { key: "Shift", bubbles: true }));
    });
    await press(again);
    // "Posting…" takes the place of "Try again" in the same element, off.
    expect(document.activeElement).toBe(document.querySelector('[data-testid="compose-status"]'));
    await act(async () => answer({ kind: "retry", reason: "network", after: 3600 }));
    for (let round = 0; round < 10; round += 1) await act(async () => {});
    expect(document.activeElement?.textContent).toBe(en["compose.tryAgain"]);
  });

  it("puts each description right after its photo in the reading order", async () => {
    const memory = memoryApi({}, { photos: quickKit() });
    await show(memory);
    await press(await findButton(en["compose.addPhotos"]));
    const order = [...document.querySelectorAll<HTMLElement>("[aria-label]")]
      .map((element) => element.getAttribute("aria-label") ?? "")
      .filter((label) => /^(Photo|Description of Photo) \d/.test(label));
    expect(order).toEqual([
      "Photo 1 of 2, no description yet",
      "Description of Photo 1 of 2",
      "Photo 2 of 2, no description yet",
      "Description of Photo 2 of 2",
    ]);
  });
});

describe("the form's order", () => {
  it("puts the text first, then the photos, and what happens right above the buttons", async () => {
    const memory = memoryApi({}, { photos: quickKit() });
    memory.publishSteps({ kind: "retry", reason: "network", after: null });
    await show(memory);
    await press(await findButton(en["compose.addPhotos"]));
    await press(await findButton(en["compose.post"]));
    await findButton(en["compose.stop"]);
    const text = document.body.textContent ?? "";
    const at = (part: string) => {
      const index = text.indexOf(part);
      if (index === -1) throw new Error(`not on the screen: ${part}`);
      return index;
    };
    expect(at(en["compose.label"])).toBeLessThan(at(en["compose.languageWhy"]));
    expect(at(en["compose.languageWhy"])).toBeLessThan(at("Photo 1 of 2"));
    expect(at("Photo 2 of 2")).toBeLessThan(at(en["compose.wait.network"]));
    // The reason is the last thing before the buttons.
    const reason = at(en["compose.wait.network"]);
    expect(reason).toBeGreaterThan(at("Up to 31 photos."));
    expect(reason).toBeLessThan(at(en["compose.stop"]));
    expect(at(en["compose.stop"])).toBeLessThan(at(en["compose.tryNow"]));
  });
});

describe("closing the tab", () => {
  const unload = () => {
    const event = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(event);
    return event.defaultPrevented;
  };

  it("asks first while a post is on its way, also after Stop, and not for text alone", async () => {
    const memory = memoryApi();
    memory.publishSteps({ kind: "hang" });
    await show(memory);
    expect(unload()).toBe(false);
    const field = document.querySelector<HTMLTextAreaElement>("textarea");
    if (field === null) throw new Error("no field");
    await act(async () => {
      const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
      set?.call(field, "On its way");
      field.dispatchEvent(new Event("input", { bubbles: true }));
    });
    // A draft of text alone stays in memory and asks nothing.
    expect(unload()).toBe(false);
    await press(await findButton(en["compose.post"]));
    expect(unload()).toBe(true);
    // Stopped, the pending post stays, and its manifest may be registered.
    await press(await findButton(en["compose.stop"]));
    expect(unload()).toBe(true);
  });

  it("asks first while the draft holds a photo", async () => {
    const memory = memoryApi({}, { photos: quickKit() });
    await show(memory);
    expect(unload()).toBe(false);
    await press(await findButton(en["compose.addPhotos"]));
    expect(unload()).toBe(true);
  });
});
