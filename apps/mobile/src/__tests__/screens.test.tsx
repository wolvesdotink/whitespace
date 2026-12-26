import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { Platform } from "react-native";
import { ROUTES } from "../testing/routes";

let mockLanguageTags: string[] = ["en-US"];

jest.mock("expo-localization", () => ({
  useLocales: () => mockLanguageTags.map((languageTag) => ({ languageTag })),
}));

async function renderAt(languageTags: string[], initialUrl = "/") {
  mockLanguageTags = languageTags;
  await renderRouter(ROUTES, { initialUrl });
}

// The tests run without the native core, as a phone build does today, so
// every tab that needs an account says that this build has none.
const NO_ACCOUNTS = {
  en: "This build is not connected to Whitespace",
  de: "Diese Version ist nicht mit Whitespace verbunden",
} as const;

/**
 * Each tab with its URL, tab name and the title its screen shows. `spoken` is
 * the name VoiceOver reads on iOS, where the tabs are buttons. The tests run
 * as iOS unless they say otherwise.
 */
const TABS = [
  {
    url: "/",
    tab: "Home",
    spoken: "Home, tab, 1 of 4",
    title: NO_ACCOUNTS.en,
  },
  {
    url: "/explore",
    tab: "Explore",
    spoken: "Explore, tab, 2 of 4",
    title: NO_ACCOUNTS.en,
  },
  {
    url: "/create",
    tab: "Create",
    spoken: "Create, tab, 3 of 4",
    title: NO_ACCOUNTS.en,
  },
  {
    url: "/profile",
    tab: "Profile",
    spoken: "Profile, tab, 4 of 4",
    title: NO_ACCOUNTS.en,
  },
] as const;

describe("the tabs", () => {
  it.each(TABS)("renders $url with its title and the tab bar", async ({ url, title }) => {
    await renderAt(["en-US"], url);
    expect(screen.getByRole("heading", { name: title })).toBeOnTheScreen();
    for (const tab of TABS) {
      expect(screen.getByRole("button", { name: tab.spoken })).toBeOnTheScreen();
    }
  });

  it.each(["/u/alice", "/followers", "/following"])(
    "says at %s that this build has no accounts, with a way back",
    async (url) => {
      await renderAt(["en-US"], url);
      expect(screen.getByRole("heading", { name: NO_ACCOUNTS.en })).toBeOnTheScreen();
      expect(screen).toHavePathname(url);
      await fireEvent.press(screen.getByRole("button", { name: MESSAGES.en["common.back"] }));
      expect(screen).toHavePathname("/");
    },
  );

  it("names the tabs on iOS with their position and selects the current one", async () => {
    await renderAt(["en-US"], "/profile");
    const names = screen
      .getAllByRole("button", { name: /\d$/ })
      .map((tab) => (tab.props as { accessibilityLabel?: string }).accessibilityLabel);
    expect(names).toEqual(TABS.map((t) => t.spoken));
    expect(screen.getByRole("button", { selected: true, name: TABS[3].spoken })).toBeTruthy();
  });

  it("names the tabs on Android by their labels, as tabs", async () => {
    const platform = jest.replaceProperty(Platform, "OS", "android");
    try {
      await renderAt(["en-US"], "/profile");
      const names = screen
        .getAllByRole("tab")
        .map((tab) => (tab.props as { accessibilityLabel?: string }).accessibilityLabel);
      expect(names).toEqual(TABS.map((t) => t.tab));
      expect(screen.getByRole("tab", { selected: true, name: TABS[3].tab })).toBeTruthy();
    } finally {
      platform.restore();
    }
  });
});

describe("tab bar", () => {
  it("switches tabs", async () => {
    await renderAt(["en-US"]);
    for (const { spoken, title } of [...TABS.slice(1), TABS[0]]) {
      await fireEvent.press(screen.getByRole("button", { name: spoken }));
      expect(screen.getByRole("heading", { name: title })).toBeOnTheScreen();
      expect(screen.getByRole("button", { name: spoken, selected: true })).toBeTruthy();
    }
  });
});

describe("home", () => {
  it("starts without a logo", async () => {
    await renderAt(["en-US"]);
    expect(screen.queryByRole("img", { name: "Whitespace" })).toBeNull();
  });
});

describe("locales", () => {
  it("falls back to English for an unsupported locale", async () => {
    await renderAt(["fr-FR"]);
    expect(screen.getByText(NO_ACCOUNTS.en)).toBeOnTheScreen();
  });

  it("uses the first supported locale in the device's list", async () => {
    await renderAt(["fr-FR", "de-AT"]);
    expect(screen.getByText(NO_ACCOUNTS.de)).toBeOnTheScreen();
  });

  it("stays left to right when the device uses an RTL language we do not ship", async () => {
    await renderAt(["ar-EG"]);
    expect(screen.getByText(NO_ACCOUNTS.en)).toBeOnTheScreen();
    expect(screen.getByTestId("i18n-root")).toHaveStyle({ direction: "ltr" });
  });
});

describe("not-found screen", () => {
  it.each([
    ["en-US", "This page does not exist.", "Go to the home screen"],
    ["de-DE", "Diese Seite gibt es nicht.", "Zur Startseite"],
  ])("renders in %s for an unknown route", async (languageTag, body, home) => {
    await renderAt([languageTag], "/does-not-exist");
    expect(screen.getByText(body)).toBeOnTheScreen();
    expect(screen.getByText(home)).toBeOnTheScreen();
  });
});
