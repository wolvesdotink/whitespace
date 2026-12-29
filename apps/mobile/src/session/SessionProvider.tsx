import {
  createContext,
  type ReactNode,
  useContext,
  useEffect,
  useState,
  useSyncExternalStore,
} from "react";
import { endStores, storesFor } from "../state/accountStores";
import {
  type AccountApi,
  type ReaderApi,
  SessionController,
  type SessionState,
} from "./controller";
import { defaultEnvironment } from "./environment";
import type { SessionEnvironment } from "./environment-types";

const ControllerContext = createContext<SessionController | null>(null);

/**
 * The environment the session starts from. Tests put another one around the
 * app; the app uses the platform's own.
 */
export const SessionEnvironmentContext = createContext<(() => SessionEnvironment) | null>(null);

/**
 * Holds the session for everything below it. It renders its children at
 * once; the session starts loading after the first render, from storage on
 * this device and never from the network, so nothing waits for the hub
 * before the first paint.
 */
export function SessionProvider({ children }: { children: ReactNode }) {
  const makeEnvironment = useContext(SessionEnvironmentContext) ?? defaultEnvironment;
  const [environment] = useState(makeEnvironment);
  const [controller] = useState(() => new SessionController(environment));
  useEffect(() => {
    void controller.start();
  }, [controller]);
  // The account API of a session that ended, by a sign-out, a deletion or
  // another account, takes its stores' images with it,
  // and what the platform kept of its reading.
  useEffect(() => {
    let last: AccountApi | null = null;
    const check = () => {
      const state = controller.getState();
      const api = state.status === "signed_in" ? state.api : null;
      if (last !== null && last !== api) {
        endStores(last);
        if (environment.kind === "available") environment.emptyCaches?.();
      }
      if (api !== null && last !== api) {
        storesFor(api).kept.start();
        storesFor(api).conversations.startKeeping();
      }
      last = api;
    };
    check();
    const stop = controller.subscribe(check);
    return () => {
      stop();
      if (last === null) return;
      // Android can build the app's screens anew in the same process. From here
      // on the new ones keep the words, and this run sends nothing by itself.
      const { conversations, kept, draft, partDrafts, partStories, projectStories, storyDraft } =
        storesFor(last);
      kept.end();
      conversations.stopKeeping();
      for (const post of [draft, ...partDrafts.all()]) post.stop();
      for (const story of [storyDraft, ...partStories.all(), ...projectStories.all()]) story.rest();
    };
  }, [controller, environment]);
  return <ControllerContext value={controller}>{children}</ControllerContext>;
}

function useController(): SessionController {
  const controller = useContext(ControllerContext);
  if (controller === null) throw new Error("useSession needs a SessionProvider above it.");
  return controller;
}

/** The session state, and the controller for its actions. */
export function useSession(): { state: SessionState; actions: SessionController } {
  const controller = useController();
  const state = useSyncExternalStore(
    controller.subscribe,
    controller.getState,
    controller.getState,
  );
  return { state, actions: controller };
}

/** The signed-in account's API, or `null` while no account is signed in. */
export function useAccountApi(): AccountApi | null {
  const { state } = useSession();
  return state.status === "signed_in" ? state.api : null;
}

/**
 * Whether the app is open for a visitor: this device holds no account. Not
 * while the welcome screen has the reason to give why one left the device.
 */
export function isVisitor(state: SessionState): boolean {
  return state.status === "none" && state.ended === undefined;
}

/**
 * What reads a public page: the signed-in account, or a visitor once the
 * app knows that this device holds no account. `null` until then, so a slow
 * start never shows a person the page as if they had none.
 */
export function useReaderApi(): ReaderApi | null {
  const { state, actions } = useSession();
  if (isVisitor(state)) return actions.visitorApi();
  return state.status === "signed_in" ? state.api : null;
}

/**
 * Whether the person should see onboarding instead of the tabs: on a
 * platform that can hold an account, while it holds none that is signed in
 * and through with onboarding.
 */
export function needsOnboarding(state: SessionState): boolean {
  switch (state.status) {
    case "loading":
    case "unavailable":
      return false;
    case "signed_in":
      return state.step !== "done";
    default:
      return true;
  }
}
