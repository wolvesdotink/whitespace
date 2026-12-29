// The whole app on a device and a hub in memory, and the first steps in it.
// A test file mocks `expo-localization` and `useLegalText` itself: Jest lifts
// a mock only within its own file.

import type { MESSAGES } from "@whitespace/i18n";
import { fireEvent, renderRouter, screen } from "expo-router/testing-library";
import type { ReactNode } from "react";
import type { SessionEnvironment } from "../session/environment-types";
import { SessionEnvironmentContext } from "../session/SessionProvider";
import { putPhraseOff, typePhrase } from "./phrase";
import { ROUTES } from "./routes";

type Texts = (typeof MESSAGES)["en" | "de"];

/** Opens the app at `initialUrl`. */
export function openAppAt(initialUrl: string, environment: SessionEnvironment) {
  const wrapper = ({ children }: { children: ReactNode }) => (
    <SessionEnvironmentContext value={() => environment}>{children}</SessionEnvironmentContext>
  );
  return renderRouter(ROUTES, { initialUrl, wrapper });
}

export const press = async (role: "button" | "link", name: string): Promise<void> =>
  fireEvent.press(await screen.findByRole(role, { name }));

/** Walks from the welcome screen to the profile setup. */
export async function createAccount(m: Texts): Promise<void> {
  await press("button", m["welcome.create"]);
  await screen.findByRole("heading", { name: m["profileSetup.title"] });
}

/** Fills in the profile setup. Once the hub takes it, the way back into the account follows. */
export async function fillProfile(m: Texts, handle: string, name: string): Promise<void> {
  await fireEvent.changeText(await screen.findByLabelText(m["profileForm.handle"]), handle);
  await fireEvent.changeText(await screen.findByLabelText(m["profileForm.name"]), name);
  await press("button", m["profileSetup.save"]);
}

/** Names the account and goes on without the words, which ends onboarding. */
export async function finishProfile(m: Texts, handle: string, name: string): Promise<void> {
  await fillProfile(m, handle, name);
  await putPhraseOff(m);
}

/** Names the account and types the words back, which ends onboarding and leaves no root key here. */
export async function keepWords(m: Texts, handle: string, name: string): Promise<void> {
  await fillProfile(m, handle, name);
  await typePhrase(m);
  await press("button", m["recovery.finish"]);
}
