// The composer with react-native-web in a DOM, for what only the web build
// does: the browser's file picker, focus after a photo moves or leaves, and
// the question before the tab closes while a form holds unsent words.

import type { WhitespaceCrypto } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { ExpoRoot } from "expo-router";
import { getMockContext } from "expo-router/build/testing-library/mock-config";
import { act, type ReactElement, type ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { CommentsScreen } from "../comments/CommentsScreen";
import { ComposeScreen } from "../compose/ComposeScreen";
import { UnloadGuard } from "../compose/UnloadGuard";
import { NewOrganisationScreen } from "../organisations/NewOrganisationScreen";
import { OrganisationScreen } from "../organisations/OrganisationScreen";
import { cropFor } from "../photos/plan";
import type { PhotoPrep } from "../photos/prepare";
import { webPhotoEncoder, webPickPhotos } from "../photos/webPhotos";
import { ProfileForm } from "../profile/ProfileForm";
import { webRecordings } from "../recordings/webRecordings";
import { ReportScreen } from "../report/ReportScreen";
import type { AccountApi, PhotoKit } from "../session/controller";
import { endStores, storesFor } from "../state/accountStores";
import { StoryWriter } from "../stories/StoryWriter";
import { memoryApi, OWN, type PublishStep, profileOf, textPost } from "../testing/memoryApi";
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

async function show(
  memory: ReturnType<typeof memoryApi>,
  screen = <ComposeScreen api={memory.api} />,
) {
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
            {screen}
            <UnloadGuard api={memory.api} />
          </ThemeProvider>
        </IntlProvider>
      </SafeAreaProvider>
    ),
  };
  await act(async () => root?.render(<ExpoRoot context={getMockContext(routes)} location="/" />));
}

/** The button whose text or label is `name`, once the screen shows it. */
async function findButton(name: string, within: ParentNode = document): Promise<HTMLElement> {
  for (let round = 0; round < 20; round += 1) {
    const found = [...within.querySelectorAll<HTMLElement>('[role="button"]')].find(
      (element) => element.textContent === name || element.ariaLabel === name,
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
  it("opens the camera for a video where the browser of a phone can, and nowhere else", async () => {
    const kit = () => webRecordings(jest.fn(), {} as WhitespaceCrypto, true);
    expect(kit().film).toBeUndefined();
    Object.defineProperty(HTMLInputElement.prototype, "capture", {
      configurable: true,
      value: "",
    });
    const filming = kit().film?.open("post");
    Reflect.deleteProperty(HTMLInputElement.prototype, "capture");
    const input = document.querySelector<HTMLInputElement>('input[type="file"]');
    expect(input?.accept).toBe("video/*");
    expect(input?.getAttribute("capture")).toBe("environment");
    input?.dispatchEvent(new Event("cancel"));
    expect(await filming).toEqual({ kind: "closed" });
  });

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

it("uploads and shows the browser's JPEG without the Exif and Photoshop blocks beside the picture", async () => {
  const block = (marker: number, body: string) => [
    ...[0xff, marker, 0, body.length + 2],
    ...Buffer.from(body, "latin1"),
  ];
  const start = [0xff, 0xd8, ...block(0xe0, "JFIF\0\x01\x01\0\0\x01\0\x01\0\0")];
  const added = [...block(0xe1, "Exif\0\0MM"), ...block(0xed, "Photoshop 3.0\x008BIM")];
  const picture = [...block(0xdb, "table"), 0xff, 0xda, 0, 2, 7, 0xff, 0xd9];
  const shown: unknown[] = [];
  Object.assign(globalThis, {
    createImageBitmap: async (_: Blob, options?: ImageBitmapOptions) => {
      // As Safari before 17.2, which does not know the value.
      if (options?.imageOrientation === "from-image") throw new TypeError("Type error");
      return { width: 400, height: 300, close: () => {} };
    },
    // The Blob of jsdom hands out no bytes.
    Blob: jest.requireActual<typeof import("node:buffer")>("node:buffer").Blob,
  });
  Object.assign(URL, { createObjectURL: (blob: unknown) => shown.push(blob) && "blob:copy" });
  Object.assign(HTMLCanvasElement.prototype, {
    getContext: () => ({ fillRect: () => {}, drawImage: () => {} }),
    toBlob: (done: (blob: Blob) => void) =>
      done(new Blob([Uint8Array.from([...start, ...added, ...picture])])),
  });
  const copy = await webPhotoEncoder(new Uint8Array(1), "image/png", (w, h) => cropFor(w, h, 5));
  const bytes = await copy?.blob.arrayBuffer();
  expect([...new Uint8Array(bytes ?? [])]).toEqual([...start, ...picture]);
  expect(shown).toEqual([copy?.blob]);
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
    // This DOM, as some browsers, keeps focus on an element that turns off.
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
  it("puts the text first, then the photos, then the choices, and what happens right above the buttons", async () => {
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
    const words = document.querySelector(`[aria-label="${en["compose.label"]}"]`);
    const photo = document.querySelector('[aria-label^="Photo 1 of 2"]');
    if (words === null || photo === null) throw new Error("no text or no photo");
    expect(words.compareDocumentPosition(photo)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
    expect(at("Photo 2 of 2")).toBeLessThan(
      at(en["topic.is"].replace("{topic}", en["topic.none"])),
    );
    // The reason is the last thing before the buttons.
    const reason = at(en["compose.wait.network"]);
    expect(reason).toBeGreaterThan(at(en["topic.is"].replace("{topic}", en["topic.none"])));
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

  const fieldOf = (testID: string) => {
    const field = document.querySelector<HTMLInputElement>(`[data-testid="${testID}"]`);
    if (field === null) throw new Error(`no field ${testID}`);
    return field;
  };
  const type = async (testID: string, words: string) => {
    const field = fieldOf(testID);
    await act(async () => {
      const set = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), "value")?.set;
      set?.call(field, words);
      field.dispatchEvent(new Event("input", { bubbles: true }));
    });
  };
  const POST = `01${"0".repeat(63)}1`;
  const PAGE = "0f".repeat(16);
  const page = (api: AccountApi) => <OrganisationScreen api={api} id={PAGE} />;
  const report = (api: AccountApi) => (
    <ReportScreen api={api} subject={{ kind: "story", story: POST }} />
  );
  const stored = { ...profileOf(OWN, "quill", "Quill"), updated_at: 0, removed_fields: [] };
  const words = { title: "Profile", submitLabel: "Save", onSaved: () => {} };
  const profile = { initial: { ...stored, held_handles: [] }, withBio: true, ...words };
  const world = () => ({
    posts: new Map([[OWN, [textPost(POST, OWN, "My own post.", 1_800_000_100)]]]),
    organisations: new Map([
      [
        PAGE,
        {
          name: "Studio North",
          description: "",
          members: [{ account: OWN, role: "owner" as const }],
          invitations: [],
        },
      ],
    ]),
  });

  it.each<[string, (api: AccountApi) => ReactElement, string, string | null]>([
    ["a post", (api) => <ComposeScreen api={api} />, "compose-text", null],
    ["a story", (api) => <StoryWriter api={api} />, "story-text", null],
    ["the profile", (api) => <ProfileForm api={api} {...profile} />, "profile-name", null],
    ["a new page", (api) => <NewOrganisationScreen api={api} />, "organisation-name", null],
    ["a page's name", page, "organisation-name", en["organisation.changeWords"]],
    ["a legal notice", page, "notice-entity", en["organisation.setNotice"]],
    ["a website", page, "website-address", en["organisation.nameWebsite"]],
    ["a report", report, "report-explanation", null],
  ])("asks first while the form for %s holds a change", async (_, form, testID, open) => {
    const memory = memoryApi(world());
    await show(memory, form(memory.api));
    if (open !== null) await press(await findButton(open));
    const before = fieldOf(testID).value;
    expect(unload()).toBe(false);
    await type(testID, "On its way");
    expect(unload()).toBe(true);
    await type(testID, before);
    expect(unload()).toBe(false);
  });

  it("asks first while a comment is unsent, not once it was sent or over the words of an earlier one", async () => {
    const text = "Earlier words.";
    const earlier = { id: "k1", text, state: "rephrase", reason: "mockery", appeal: null } as const;
    const ownComments = new Map([[POST, [earlier]]]);
    const memory = memoryApi({ ...world(), ownComments });
    await show(memory, <CommentsScreen api={memory.api} post={POST} author={OWN} />);
    await press(await findButton(en["comments.rephrase"]));
    expect(fieldOf("comment-text").value).toBe(text);
    expect(unload()).toBe(false);
    await type("comment-text", "Other words.");
    expect(unload()).toBe(true);
    await press(await findButton(en["comments.send"]));
    expect(memory.count("PUT /comments/")).toBe(1);
    expect(unload()).toBe(false);
  });

  it("asks first while the draft holds a photo", async () => {
    const memory = memoryApi({}, { photos: quickKit() });
    await show(memory);
    expect(unload()).toBe(false);
    await press(await findButton(en["compose.addPhotos"]));
    expect(unload()).toBe(true);
  });
});
