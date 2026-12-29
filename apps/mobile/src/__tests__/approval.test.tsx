// A device that is signed in lets a new one in, in the whole app: what each
// side shows, scans and asks. The exchange between the two is played here;
// packages/crypto/test/approval.hub.test.ts runs it against the real hub, and
// the browser spec `approval` with a real camera stream.

import { ApiNetworkError } from "@whitespace/api-client";
import * as core from "@whitespace/crypto";
import { type MemoryPasskeys, memoryPasskeys } from "@whitespace/crypto/test-passkeys";
import { MESSAGES } from "@whitespace/i18n";
import * as picker from "expo-image-picker";
import { router } from "expo-router";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { AppState } from "react-native";
import { AddDevice } from "../approval/AddDevice";
import type { Frame } from "../approval/frames";
import type { AccountApi } from "../session/controller";
import { type LockAnswer, phoneLock, type ScreenLock } from "../session/screenLock";
import { storesFor } from "../state/accountStores";
import { createAccount, fillProfile, finishProfile, openAppAt, press } from "../testing/app";
import { fakeHub } from "../testing/fakeHub";
import { deferred, memoryApi } from "../testing/memoryApi";
import { typePhrase } from "../testing/phrase";
import { renderScreens } from "../testing/screens";
import { environmentFor, newDevice } from "../testing/session";

// Each test walks the whole app through many screens.
jest.setTimeout(20_000);

jest.mock("expo-localization", () => ({ useLocales: () => [{ languageTag: "en-US" }] }));
jest.mock("../legal/useLegalText", () => ({
  useLegalText: () => ({ state: { kind: "none" }, retry: () => {} }),
}));
jest.mock("expo-image-picker", () => ({
  ...jest.requireActual("expo-image-picker"),
  getCameraPermissionsAsync: jest.fn(),
  requestCameraPermissionsAsync: jest.fn(),
}));
/** The phone's camera: how many views have it on, and who waits for its next picture. */
const mockCamera = {
  on: 0,
  waiting: null as ((frame: Frame | null) => void) | null,
  end: () => {},
};
jest.mock("expo", () => {
  const { useEffect, useImperativeHandle } = jest.requireActual<typeof import("react")>("react");
  const { View } = jest.requireActual<typeof import("react-native")>("react-native");
  const Scanner = ({ ref, onEnd, ...props }: { ref: React.Ref<object>; onEnd: () => void }) => {
    mockCamera.end = onEnd;
    useImperativeHandle(ref, () => ({
      frame: () =>
        new Promise((resolve) => {
          mockCamera.waiting = resolve;
        }),
    }));
    useEffect(() => {
      mockCamera.on += 1;
      return () => {
        mockCamera.on -= 1;
        mockCamera.waiting?.(null);
      };
    }, []);
    return <View {...props} />;
  };
  return {
    ...jest.requireActual("expo"),
    requireNativeView: (name: string) => (name === "WhitespaceScanner" ? Scanner : View),
  };
});

const en = MESSAGES.en;
const allowed = { granted: true } as Awaited<
  ReturnType<typeof picker.requestCameraPermissionsAsync>
>;
let crypto: core.WhitespaceCrypto;
let hubRootKey: Uint8Array;

beforeAll(async () => {
  crypto = await core.loadCrypto();
  const root = crypto.generateRootKey();
  hubRootKey = root.verifyingKey;
  root.dispose();
});
beforeEach(() => {
  jest.mocked(picker.getCameraPermissionsAsync).mockResolvedValue(allowed);
  jest.mocked(picker.requestCameraPermissionsAsync).mockResolvedValue(allowed);
});
afterEach(() => jest.restoreAllMocks());

/** The code of `text` as a camera sees it that stands straight before it. */
function pictureOf(text: string): Frame {
  const modules = crypto.drawCode(text);
  const side = Math.sqrt(modules.length);
  const width = (side + 8) * 4;
  const luma = new Uint8Array(width * width).fill(230);
  for (let y = 0; y < side * 4; y++) {
    for (let x = 0; x < side * 4; x++) {
      const dark = modules[Math.floor(y / 4) * side + Math.floor(x / 4)] === 1;
      if (dark) luma[(y + 16) * width + x + 16] = 30;
    }
  }
  return { luma, width, height: width };
}

/** Holds `frame` before the camera. */
async function see(frame: Frame): Promise<void> {
  await waitFor(() => expect(mockCamera.waiting).not.toBeNull());
  const { waiting } = mockCamera;
  mockCamera.waiting = null;
  await act(async () => waiting?.(frame));
}

type Exchange = {
  signIn?: typeof core.signInByApproval;
  approve?: typeof core.approveDevice;
  passkeys?: MemoryPasskeys;
  screenLock?: ScreenLock;
};

/** Opens the app, on a new device unless the caller names one. */
function open(
  { signIn, approve, passkeys, screenLock }: Exchange,
  { device, hub } = { device: newDevice(), hub: fakeHub(crypto) },
) {
  const loadCore = async () => ({
    ...core,
    ...(signIn && { signInByApproval: signIn }),
    ...(approve && { approveDevice: approve }),
    // Until the app read which passkeys there are, one may do.
    ...(passkeys && { readOpeners: () => Promise.reject(new Error("not read")) }),
  });
  return openAppAt(
    "/",
    environmentFor(
      device,
      { fetch: hub.fetch, hubRootKey },
      { loadCore, ...(passkeys && { passkeys }), ...(screenLock && { screenLock }) },
    ),
  );
}

const offline = new ApiNetworkError(false);
const code = () => crypto.newDevice(hubRootKey).code();
const until = core.unixSeconds(0);
/** Names the account and types its words back, so that the device holds no key to it any more. */
async function keptWords(): Promise<string> {
  await fillProfile(en, "quill", "Quill");
  const phrase = await typePhrase(en);
  await press("button", en["recovery.finish"]);
  return phrase;
}

/** Waits for the other device until the person leaves. */
const waiting = ({ signal }: { signal: AbortSignal }) =>
  new Promise<core.NotApproved>((resolve) => {
    signal.addEventListener("abort", () => resolve({ ok: false, step: "stopped" }));
  });

describe("the new device", () => {
  /** Opens the page as a person without an account does. */
  async function atSignIn(exchange: Exchange, device = newDevice()) {
    await open(exchange, { device, hub: fakeHub(crypto) });
    await press("link", en["welcome.signIn"]);
    await press("link", en["approval.use"]);
  }

  it("shows its code, asks whose account it is, and is signed in on a yes", async () => {
    let own: boolean | null = null;
    let account = "";
    const device = newDevice();
    const signIn: typeof core.signInByApproval = async (loaded, options) => {
      options.showCode({ text: code(), until });
      own = await options.confirm({ account: "", handle: "quill" });
      // It stands for the sign-in: both end with an account and a device of it.
      const created = await core.createAccount(loaded, options);
      if (!created.ok) throw new Error(created.step);
      account = created.record.account;
      return created;
    };
    await atSignIn({ signIn, passkeys: memoryPasskeys() }, device);
    expect(await screen.findByText(/Is .*@quill.* your account\?/)).toBeOnTheScreen();
    await press("button", en["approval.mine"]);
    expect(await screen.findByText(en["profileSetup.title"])).toBeOnTheScreen();
    expect(own).toBe(true);
    // The app offers it a passkey of its own, now or later.
    expect(device.passkeyWish.of(account).read()).toBe("offer");
  });

  it("says that nobody was signed in after a no, and makes a new code", async () => {
    const answers: boolean[] = [];
    const signIn: typeof core.signInByApproval = async (_, options) => {
      options.showCode({ text: code(), until });
      if (answers.length > 0) return waiting(options);
      answers.push(await options.confirm({ account: "", handle: null }));
      return { ok: false, step: "refused" };
    };
    await atSignIn({ signIn });
    expect(await screen.findByText(en["approval.whoseUnnamed"])).toBeOnTheScreen();
    await press("button", en["approval.notMine"]);
    expect(await screen.findByText(en["approval.error.refused"])).toBeOnTheScreen();
    expect(answers).toEqual([false]);
    await press("button", en["approval.newCode"]);
    expect(await screen.findByTestId("approval-code")).toBeOnTheScreen();
  });

  it("ends the exchange on another way and on leaving, and begins none before the last one is over", async () => {
    const signals: AbortSignal[] = [];
    let end = () => {};
    const signIn: typeof core.signInByApproval = (_, options) => {
      signals.push(options.signal);
      options.showCode({ text: code(), until });
      if (signals.length > 1) return waiting(options);
      options.onTrouble?.(offline);
      return new Promise((resolve) => {
        end = () => resolve({ ok: false, step: "stopped" });
      });
    };
    await atSignIn({ signIn });
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    await press("button", en["approval.scanInstead"]);
    expect(signals.map((signal) => signal.aborted)).toEqual([true]);
    // The last request of the first one is still on the way.
    await press("button", en["approval.showInstead"]);
    expect(await screen.findByText(en["approval.leaveNew"])).toBeOnTheScreen();
    expect(signals).toHaveLength(1);
    await act(async () => end());
    expect(await screen.findByTestId("approval-code")).toBeOnTheScreen();
    await press("button", en["common.back"]);
    expect(signals.map((signal) => signal.aborted)).toEqual([true, true]);
  });

  it("shows the account that another tab signed in while this one waited", async () => {
    const signIn: typeof core.signInByApproval = async (loaded, options) => {
      const created = await core.createAccount(loaded, options);
      if (!created.ok) throw new Error(created.step);
      throw new core.StoreOccupiedError();
    };
    await atSignIn({ signIn });
    expect(await screen.findByText(en["profileSetup.title"])).toBeOnTheScreen();
  });

  it("scans the code of a computer instead, and shows the digits to type there", async () => {
    const shown = crypto.showApproval(hubRootKey).code();
    const codes: (string | null)[] = [];
    const signIn: typeof core.signInByApproval = (_, options) => {
      codes.push(options.code);
      if (options.code === null) options.showCode({ text: code(), until });
      else options.showDigits("012345");
      return waiting(options);
    };
    await atSignIn({ signIn });
    await press("button", en["approval.scanInstead"]);
    await see(pictureOf(shown));
    expect(await screen.findByText("0 1 2 3 4 5")).toBeOnTheScreen();
    expect(codes).toEqual([null, shown]);
    expect(mockCamera.on).toBe(0);
  });
});

describe("the device that is signed in", () => {
  /** The page that adds a device, where the key is still on this one, or behind the words or a passkey. */
  async function adding(
    approve: typeof core.approveDevice,
    key: "held" | "words" | MemoryPasskeys,
    screenLock?: ScreenLock,
  ) {
    const place = { device: newDevice(), hub: fakeHub(crypto) };
    await open({ approve, ...(screenLock && { screenLock }) }, place);
    await createAccount(en);
    let phrase = "";
    if (key === "held") await finishProfile(en, "quill", "Quill");
    else phrase = await keptWords();
    await screen.findByLabelText("Home, tab, 1 of 4");
    if (typeof key !== "string") {
      await screen.unmount();
      await open({ approve, passkeys: key }, place);
      await screen.findByLabelText("Home, tab, 1 of 4");
    }
    await act(async () => router.push("/signed-in-devices"));
    await press("link", en["approval.addTitle"]);
    return phrase;
  }

  it("scans the code, asks, and signs with the key that the words open", async () => {
    const keys: string[] = [];
    const scanned = code();
    const phrase = await adding(async (_, options) => {
      expect(options.code).toBe(scanned);
      const rootKey = await options.openRootKey();
      if (rootKey === null) return { ok: false, step: "refused" };
      keys.push(core.toHex(rootKey.verifyingKey));
      return { ok: true };
    }, "words");
    await see(pictureOf(scanned));
    expect(await screen.findByText(en["approval.question"])).toBeOnTheScreen();
    const other = crypto.generateRootKey();
    await fireEvent.changeText(screen.getByTestId("phrase"), other.phrase());
    await press("button", en["approval.yes"]);
    expect(await screen.findByText(en["signIn.error.other_root_key"])).toBeOnTheScreen();
    expect(keys).toEqual([]);
    await fireEvent.changeText(screen.getByTestId("phrase"), phrase);
    await press("button", en["approval.yes"]);
    expect(await screen.findByText(en["approval.added"])).toBeOnTheScreen();
    expect(keys).toHaveLength(1);
  });

  it("asks for no words while it still holds the key, and signs nothing after a no", async () => {
    const keys: (core.RootKey | null)[] = [];
    await adding(async (_, options) => {
      keys.push(await options.openRootKey());
      return keys.at(-1) === null ? { ok: false, step: "refused" } : { ok: true };
    }, "held");
    await see(pictureOf(code()));
    await press("button", en["common.cancel"]);
    expect(await screen.findByText(en["approval.error.refused"])).toBeOnTheScreen();
    expect(keys).toEqual([null]);
    await press("button", en["approval.scanAgain"]);
    await see(pictureOf(code()));
    await screen.findByText(en["approval.question"]);
    expect(screen.queryByTestId("phrase")).toBeNull();
    await press("button", en["approval.yes"]);
    expect(await screen.findByText(en["approval.added"])).toBeOnTheScreen();
    expect(keys).toEqual([null, expect.any(core.RootKey)]);
  });

  it("asks who holds the phone before the key on it signs, and asks again after another page came over it", async () => {
    const late = deferred<LockAnswer>();
    let isMissing = true;
    const ask: jest.Mock<Promise<LockAnswer>, []> = jest.fn(() =>
      ask.mock.calls.length > 1 ? Promise.resolve("yes") : late.promise,
    );
    const module = { hasLock: () => !isMissing, ask, closeQuestion: jest.fn() };
    const keys: (core.RootKey | null)[] = [];
    await adding(
      async (_, options) => {
        keys.push(await options.openRootKey());
        return { ok: true };
      },
      "held",
      phoneLock(module, () => ""),
    );
    await see(pictureOf(code()));
    expect(await screen.findByText(en["passkey.noLock"])).toBeOnTheScreen();
    isMissing = false;
    await press("button", en["approval.yes"]);
    await waitFor(() => expect(ask).toHaveBeenCalledTimes(1));
    await act(async () => router.push("/account"));
    expect(module.closeQuestion).toHaveBeenCalledTimes(1);
    await act(async () => late.resolve("yes"));
    await act(async () => router.back());
    expect(await screen.findByText(en["passkey.error.not_confirmed"])).toBeOnTheScreen();
    expect(keys).toEqual([]);
    await press("button", en["approval.yes"]);
    expect(await screen.findByText(en["approval.added"])).toBeOnTheScreen();
    expect(keys).toEqual([expect.any(core.RootKey)]);
  });

  describe("with a passkey", () => {
    const passkey = {
      ...{ id: "p", credentialId: new Uint8Array([1]), name: "Phone", madeAt: 0 },
      ...{ opened: true, takenAt: null, takenBy: null },
    };
    type Used = Awaited<ReturnType<AccountApi["passkeys"]["use"]>>;

    /** The page alone, on a device whose system answers with `used`. */
    async function alone(holdsKey: boolean, used: Promise<Used>) {
      const memory = memoryApi({ passkeys: [], holdsRootKey: holdsKey });
      const use = jest.fn(() => used);
      const api: AccountApi = {
        ...memory.api,
        passkeys: { ...memory.api.passkeys, use },
        approveDevice: async ({ askKey }) =>
          (await askKey(null)) === null ? { kind: "approval", why: "refused" } : null,
      };
      await storesFor(api).passkeys.load();
      // It came since the list was read.
      memory.world.passkeys = [passkey];
      const nothing = () => {};
      const page = { api, codes: crypto, onDone: nothing, onBack: nothing };
      await renderScreens(api, { index: () => <AddDevice {...page} /> });
      await see(pictureOf(code()));
      return use;
    }

    it("asks for it, also while it still holds the key", async () => {
      await alone(true, new Promise(() => {}));
      const yes = await screen.findByRole("button", { name: en["approval.yesPasskey"] });
      expect(yes).toBeEnabled();
      expect(screen.queryByRole("button", { name: en["approval.yes"] })).toBeNull();
    });

    it("opens one sheet for two presses at once", async () => {
      const use = await alone(false, new Promise(() => {}));
      const yes = await screen.findByRole("button", { name: en["approval.yesPasskey"] });
      await act(async () => void (await Promise.all([fireEvent.press(yes), fireEvent.press(yes)])));
      expect(use).toHaveBeenCalledTimes(1);
    });

    it("takes one answer, and overwrites the secret of a passkey that comes after a no", async () => {
      const late = deferred<Used>();
      const secret = new Uint8Array(32).fill(7);
      await alone(false, late.promise);
      await press("button", en["approval.yesPasskey"]);
      await press("button", en["common.cancel"]);
      expect(await screen.findByText(en["approval.error.refused"])).toBeOnTheScreen();
      const used = { ok: true, id: new Uint8Array([1]), account: null, secret } as const;
      await act(async () => late.resolve({ ok: true, value: used }));
      expect(secret).toEqual(new Uint8Array(32));
      expect(screen.getByText(en["approval.error.refused"])).toBeOnTheScreen();
    });
  });

  it("lets the person say no while the system asks for the passkey", async () => {
    const passkeys = memoryPasskeys();
    const keys: (core.RootKey | null)[] = [];
    await adding(async (_, options) => {
      keys.push(await options.openRootKey());
      return { ok: false, step: "refused" };
    }, passkeys);
    await see(pictureOf(code()));
    passkeys.waits = true;
    await press("button", en["approval.yesPasskey"]);
    expect(passkeys.question.isOpen()).toBe(true);
    await press("button", en["common.cancel"]);
    expect(await screen.findByText(en["approval.error.refused"])).toBeOnTheScreen();
    expect(passkeys.question.isOpen()).toBe(false);
    expect(keys).toEqual([null]);
  });

  it("shows a code itself where it has no camera, and asks for the digits until they fit", async () => {
    const typed: (string | null)[] = [];
    await adding(async (_, options) => {
      options.showCode({ text: crypto.showApproval(hubRootKey).code(), until });
      typed.push(await options.askDigits(false), await options.askDigits(true));
      return { ok: false, step: "digits" };
    }, "held");
    await press("button", en["approval.noCamera"]);
    const field = await screen.findByLabelText(en["approval.digitsLabel"]);
    await fireEvent.changeText(field, "12 345");
    expect(screen.getByRole("button", { name: en["approval.goOn"] })).toBeDisabled();
    await fireEvent.changeText(field, "123 456");
    await press("button", en["approval.goOn"]);
    expect(await screen.findByText(en["approval.digitsWrong"])).toBeOnTheScreen();
    await fireEvent.changeText(screen.getByLabelText(en["approval.digitsLabel"]), "654321");
    await press("button", en["approval.goOn"]);
    expect(await screen.findByText(en["approval.error.digits"])).toBeOnTheScreen();
    expect(typed).toEqual(["123456", "654321"]);
  });

  it("says why it needs the camera before the phone asks, and has another way after a refusal", async () => {
    const refused = { ...allowed, granted: false };
    jest.mocked(picker.getCameraPermissionsAsync).mockResolvedValue(refused);
    jest.mocked(picker.requestCameraPermissionsAsync).mockResolvedValue(refused);
    await adding(async (_, options) => {
      options.onTrouble?.(offline);
      return waiting(options);
    }, "held");
    expect(await screen.findByText(en["scan.whyPhone"])).toBeOnTheScreen();
    expect(picker.requestCameraPermissionsAsync).not.toHaveBeenCalled();
    await press("button", en["camera.open"]);
    expect(await screen.findByText(en["scan.refusedPhone"])).toBeOnTheScreen();
    expect(mockCamera.on).toBe(0);
    await press("button", en["approval.noCamera"]);
    expect(await screen.findByText(en["approval.leave"])).toBeOnTheScreen();
    expect(screen.getByText(en["problem.unreachable"])).toBeOnTheScreen();
  });

  it("has the camera on only while the app shows, and says when it gives no picture", async () => {
    const changes: ((state: "active" | "background") => void)[] = [];
    jest.spyOn(AppState, "addEventListener").mockImplementation((_, listener) => {
      changes.push(listener);
      return { remove: () => void changes.splice(changes.indexOf(listener), 1) };
    });
    const now = (state: "active" | "background") =>
      act(() => {
        for (const change of [...changes]) change(state);
      });
    await adding(async (_, options) => waiting(options), "held");
    await waitFor(() => expect(mockCamera.on).toBe(1));
    await now("background");
    expect(mockCamera.on).toBe(0);
    await now("active");
    expect(mockCamera.on).toBe(1);
    await act(() => mockCamera.end());
    expect(await screen.findByText(en["scan.none"])).toBeOnTheScreen();
    expect(mockCamera.on).toBe(0);
  });
});
