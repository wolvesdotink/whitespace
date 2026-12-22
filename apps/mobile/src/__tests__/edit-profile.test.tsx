// The edit screen reads the profile before it shows the form: a read that
// fails, also one that rejects, shows a notice with a way to try again.

import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { fireEvent, renderRouter, screen } from "expo-router/testing-library";
import type { ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { Text } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { EditProfile } from "../app/edit-profile";
import type { AccountApi, Outcome, OwnProfile } from "../session/controller";
import { memoryApi } from "../testing/memoryApi";

const PHONE = {
  frame: { x: 0, y: 0, width: 360, height: 780 },
  insets: { top: 47, right: 0, bottom: 34, left: 0 },
};

const en = MESSAGES.en;

// Fixture content lives only in tests. Every name is made up.
const PROFILE = {
  account: "a".repeat(32),
  handle: "quill",
  display_name: "Quill",
  bio: null,
  created_at: 1_800_000_000,
  updated_at: 1_800_000_000,
  removed_fields: [],
  held_handles: [],
  next_handle_change_at: null,
} as OwnProfile;

/** An account API whose profile reads come from `reads`, one per call. */
function fakeApi(reads: (() => Promise<Outcome<OwnProfile | null>>)[]): AccountApi {
  let call = 0;
  return {
    ...memoryApi().api,
    readProfile: () => {
      const read = reads[Math.min(call, reads.length - 1)];
      call += 1;
      if (read === undefined) throw new Error("no read");
      return read();
    },
  };
}

async function renderEdit(api: AccountApi) {
  const wrap = (children: ReactNode) => (
    <SafeAreaProvider initialMetrics={PHONE}>
      <IntlProvider locale="en" messages={en}>
        <ThemeProvider scheme="light">{children}</ThemeProvider>
      </IntlProvider>
    </SafeAreaProvider>
  );
  await renderRouter(
    {
      index: () => wrap(<EditProfile api={api} />),
      profile: () => <Text>profile screen</Text>,
    },
    { initialUrl: "/" },
  );
}

describe("the edit screen", () => {
  it("shows a notice when the read rejects, and the form after a new try", async () => {
    const api = fakeApi([
      () => Promise.reject(new Error("the read broke")),
      async () => ({ ok: true, value: PROFILE }),
    ]);
    await renderEdit(api);
    const again = await screen.findByRole("button", { name: en["common.tryAgain"] });
    expect(screen.queryByDisplayValue("Quill")).toBeNull();
    await fireEvent.press(again);
    expect(await screen.findByDisplayValue("Quill")).toBeOnTheScreen();
  });

  it("shows a notice when the hub refuses the read, never an empty form", async () => {
    const api = fakeApi([async () => ({ ok: false, problem: { kind: "unexpected" } })]);
    await renderEdit(api);
    expect(await screen.findByRole("button", { name: en["common.tryAgain"] })).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["editProfile.save"] })).toBeNull();
  });

  it("offers Cancel after a failed read, which leaves the screen", async () => {
    const api = fakeApi([async () => ({ ok: false, problem: { kind: "unexpected" } })]);
    await renderEdit(api);
    await screen.findByRole("button", { name: en["common.tryAgain"] });
    await fireEvent.press(screen.getByRole("button", { name: en["common.cancel"] }));
    expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  });
});
