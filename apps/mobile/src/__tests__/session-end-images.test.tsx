// The images of a session are memory and addresses of the page alone; they
// end with the session that showed them: on a sign-out, on a deletion, and
// when another tab puts another account in its place without a sign-out
// this tab saw. Ended means every shown image's address is released,
// every download still running is stopped and the platform's caches are emptied.

import { act, render } from "@testing-library/react-native";
import * as core from "@whitespace/crypto";
import { type DownloadResult, loadCrypto } from "@whitespace/crypto";
import type { ReactNode } from "react";
import type { ImageDecoder } from "../images/read";
import type { AccountApi, SessionController } from "../session/controller";
import { SessionEnvironmentContext, SessionProvider, useSession } from "../session/SessionProvider";
import { storesFor } from "../state/accountStores";
import { fakeHub } from "../testing/fakeHub";
import { photo } from "../testing/memoryApi";
import {
  environmentFor,
  memoryChannels,
  newDevice,
  startedController,
  stateMatching,
} from "../testing/session";

/** A JPEG up to its frame header, which states 16 by 20 pixels. */
const JPEG = Uint8Array.from([0xff, 0xd8, 0xff, 0xc0, 0, 11, 8, 0, 20, 0, 16, 1, 1, 0x11, 0]);

const controllers: SessionController[] = [];

afterEach(() => {
  for (const controller of controllers.splice(0)) controller.dispose();
});

type Session = ReturnType<typeof useSession>;

/** Hands the test what the app's screens get from `useSession`. */
function Probe({ onSession }: { onSession: (session: Session) => void }): ReactNode {
  onSession(useSession());
  return null;
}

/**
 * One device with two tabs on one channel: `other` is a controller the
 * test drives, and the tab under test runs the app's `SessionProvider`.
 * The download serves "shown" at once and holds "held" until it is
 * stopped; the decoder records each address the app releases.
 */
async function twoTabs() {
  const crypto = await loadCrypto();
  const root = crypto.generateRootKey();
  const hubRootKey = root.verifyingKey;
  root.dispose();
  const device = newDevice();
  const hub = fakeHub(crypto);
  const channels = memoryChannels();
  const released: string[] = [];
  const stopped: string[] = [];
  const emptyCaches = jest.fn();
  const downloadImage: typeof core.downloadImage = async ({ image, signal }) => {
    if (image.original !== "held") return { ok: true, bytes: JPEG, mediaType: "image/jpeg" };
    return new Promise<DownloadResult>((resolve) => {
      signal?.addEventListener("abort", () => {
        stopped.push(image.original);
        resolve({ ok: false, reason: "aborted", attempts: [] });
      });
    });
  };
  const decodeImage: ImageDecoder = async (bytes) => {
    const uri = `blob:${released.length}-${bytes.length}`;
    return { uri, width: 16, height: 20, bytes: bytes.length, release: () => released.push(uri) };
  };
  const environment = () => {
    const made = environmentFor(
      device,
      { fetch: hub.fetch, hubRootKey },
      { channel: channels.open(), loadCore: async () => ({ ...core, downloadImage }) },
    );
    if (made.kind !== "available") throw new Error("the environment is unavailable");
    return { ...made, decodeImage, emptyCaches };
  };
  const other = await startedController(environment());
  controllers.push(other);
  await other.create();

  let tab: Session | undefined;
  const made = environment();
  await render(
    <SessionEnvironmentContext value={() => made}>
      <SessionProvider>
        <Probe
          onSession={(session) => {
            tab = session;
          }}
        />
      </SessionProvider>
    </SessionEnvironmentContext>,
  );
  const current = () => {
    if (tab === undefined) throw new Error("the tab did not render");
    return tab;
  };
  const signedIn = await act(() =>
    stateMatching(current().actions, (state) => state.status === "signed_in"),
  );
  if (signedIn.status !== "signed_in") throw new Error("the tab is not signed in");
  controllers.push(current().actions);
  return { other, tab: current, api: signedIn.api, released, stopped, emptyCaches };
}

/** Shows one image whose bytes arrived and one still on its way. */
async function showImages(api: AccountApi) {
  const { images } = storesFor(api);
  images.want(photo("shown"));
  images.want(photo("held"));
  await act(async () => {
    await new Promise<void>((resolve) => {
      const stop = images.subscribe(() => {
        if (images.stateOf(photo("shown")).kind !== "shown") return;
        stop();
        resolve();
      });
    });
  });
  const shown = images.stateOf(photo("shown"));
  if (shown.kind !== "shown") throw new Error("the image did not show");
  return shown.uri;
}

describe("the images of a session that ended", () => {
  it("are released and stopped on a sign-out", async () => {
    const { tab, api, released, stopped, emptyCaches } = await twoTabs();
    const uri = await showImages(api);
    expect(released).toEqual([]);
    expect(emptyCaches).not.toHaveBeenCalled();
    await act(() => tab().actions.signOut());
    expect(tab().state.status).toBe("signed_out");
    expect(released).toEqual([uri]);
    expect(stopped).toEqual(["held"]);
    expect(emptyCaches).toHaveBeenCalledTimes(1);
  });

  it("are released and stopped on a deletion", async () => {
    const { tab, api, released, stopped, emptyCaches } = await twoTabs();
    const uri = await showImages(api);
    await act(() => tab().actions.deleteAccount());
    expect(tab().state.status).toBe("signed_out");
    expect(released).toEqual([uri]);
    expect(stopped).toEqual(["held"]);
    expect(emptyCaches).toHaveBeenCalledTimes(1);
  });

  it("are released and stopped when another tab puts another account in place, with no sign-out between", async () => {
    const { other, tab, api, released, stopped, emptyCaches } = await twoTabs();
    const uri = await showImages(api);
    const seen: string[] = [];
    const listen = tab().actions.subscribe(() => seen.push(tab().actions.getState().status));
    // The other tab signs out, removes the account and makes a new one
    // before this tab hears of any of it.
    await other.signOut();
    await other.removeSignedOut();
    await other.create();
    const next = other.getState();
    if (next.status !== "signed_in") throw new Error("the other tab made no account");
    await act(() =>
      stateMatching(
        tab().actions,
        (state) => state.status === "signed_in" && state.account === next.account,
      ),
    );
    listen();
    expect(seen).not.toContain("signed_out");
    expect(seen).not.toContain("none");
    expect(released).toEqual([uri]);
    expect(stopped).toEqual(["held"]);
    expect(emptyCaches).toHaveBeenCalledTimes(1);
  });
});
