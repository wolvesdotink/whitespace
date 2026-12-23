// The whole app on a device and a hub in memory, and the first steps in it.
// A test file mocks `expo-localization` and `useLegalText` itself: Jest lifts
// a mock only within its own file.

import type { MESSAGES } from "@whitespace/i18n";
import { fireEvent, renderRouter, screen } from "expo-router/testing-library";
import type { ReactNode } from "react";
import type { SessionEnvironment } from "../session/environment-types";
import { SessionEnvironmentContext } from "../session/SessionProvider";
import { putPhraseOff } from "./phrase";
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
  await putPhraseOff(m);
  await screen.findByRole("heading", { name: m["profileSetup.title"] });
}

/** Fills in the profile setup, which ends onboarding once the hub takes it. */
export async function fillProfile(m: Texts, handle: string, name: string): Promise<void> {
  await fireEvent.changeText(await screen.findByLabelText(m["profileForm.handle"]), handle);
  await fireEvent.changeText(await screen.findByLabelText(m["profileForm.name"]), name);
  await press("button", m["profileSetup.save"]);
}
