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
 * Each tab with its URL, tab name and the title its screen shows, in both
 * languages. `spoken` is the name VoiceOver reads on iOS, where the tabs are
 * buttons. The tests run as iOS unless they say otherwise.
 */
const TABS = [
  {
    url: "/",
    tab: { en: "Home", de: "Start" },
    spoken: { en: "Home, tab, 1 of 5", de: "Start, Tab, 1 von 5" },
    title: NO_ACCOUNTS,
  },
  {
    url: "/explore",
    tab: { en: "Explore", de: "Entdecken" },
    spoken: { en: "Explore, tab, 2 of 5", de: "Entdecken, Tab, 2 von 5" },
    title: NO_ACCOUNTS,
  },
  {
    url: "/create",
    tab: { en: "Create", de: "Erstellen" },
    spoken: { en: "Create, tab, 3 of 5", de: "Erstellen, Tab, 3 von 5" },
    title: NO_ACCOUNTS,
  },
  {
    url: "/messages",
    tab: { en: "Messages", de: "Nachrichten" },
    spoken: { en: "Messages, tab, 4 of 5", de: "Nachrichten, Tab, 4 von 5" },
    title: { en: "Messages are not built yet", de: "Nachrichten gibt es noch nicht" },
  },
  {
    url: "/profile",
    tab: { en: "Profile", de: "Profil" },
    spoken: { en: "Profile, tab, 5 of 5", de: "Profil, Tab, 5 von 5" },
    title: NO_ACCOUNTS,
  },
] as const;

const LANGUAGES = [
  ["en", "en-US"],
  ["de", "de-DE"],
] as const;

describe.each(LANGUAGES)("in %s", (language, tag) => {
  it.each(TABS)("renders $url with its title and the tab bar", async ({ url, title }) => {
    await renderAt([tag], url);
    expect(screen.getByRole("heading", { name: title[language] })).toBeOnTheScreen();
    for (const tab of TABS) {
      expect(screen.getByRole("button", { name: tab.spoken[language] })).toBeOnTheScreen();
    }
  });

  it.each(["/u/alice", "/followers", "/following"])(
    "says at %s that this build has no accounts, with a way back",
    async (url) => {
      await renderAt([tag], url);
      expect(screen.getByRole("heading", { name: NO_ACCOUNTS[language] })).toBeOnTheScreen();
      expect(screen).toHavePathname(url);
      await fireEvent.press(
        screen.getByRole("button", { name: MESSAGES[language]["common.back"] }),
      );
      expect(screen).toHavePathname("/");
    },
  );

  it("names the tabs on iOS with their position and selects the current one", async () => {
    await renderAt([tag], "/messages");
    const names = screen
      .getAllByRole("button", { name: /\d$/ })
      .map((tab) => (tab.props as { accessibilityLabel?: string }).accessibilityLabel);
    expect(names).toEqual(TABS.map((t) => t.spoken[language]));
    expect(
      screen.getByRole("button", { selected: true, name: TABS[3].spoken[language] }),
    ).toBeTruthy();
  });

  it("names the tabs on Android by their labels, as tabs", async () => {
    const platform = jest.replaceProperty(Platform, "OS", "android");
    try {
      await renderAt([tag], "/messages");
      const names = screen
        .getAllByRole("tab")
        .map((tab) => (tab.props as { accessibilityLabel?: string }).accessibilityLabel);
      expect(names).toEqual(TABS.map((t) => t.tab[language]));
      expect(screen.getByRole("tab", { selected: true, name: TABS[3].tab[language] })).toBeTruthy();
    } finally {
      platform.restore();
    }
  });
});

describe("tab bar", () => {
  it("switches tabs", async () => {
    await renderAt(["en-US"]);
    for (const { spoken, title } of [...TABS.slice(1), TABS[0]]) {
      await fireEvent.press(screen.getByRole("button", { name: spoken.en }));
      expect(screen.getByRole("heading", { name: title.en })).toBeOnTheScreen();
      expect(screen.getByRole("button", { name: spoken.en, selected: true })).toBeTruthy();
    }
  });
});

describe("home", () => {
  it("starts without a logo", async () => {
    await renderAt(["en-US"]);
    expect(screen.queryByRole("img", { name: "Whitespace" })).toBeNull();
  });
});

describe("messages", () => {
  it.each([
    ["en-US", /end-to-end encrypted/],
    ["de-DE", /Ende-zu-Ende-verschlüsselt/],
  ])("says in %s that messages will be end-to-end encrypted", async (tag, text) => {
    await renderAt([tag], "/messages");
    expect(screen.getByText(text)).toBeOnTheScreen();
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

  it("lays out left to right for English", async () => {
    await renderAt(["en-US"]);
    expect(screen.getByTestId("i18n-root")).toHaveStyle({ direction: "ltr" });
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
