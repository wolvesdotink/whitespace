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
    title: { en: "Nothing here yet", de: "Hier ist noch nichts" },
  },
  {
    url: "/explore",
    tab: { en: "Explore", de: "Entdecken" },
    spoken: { en: "Explore, tab, 2 of 5", de: "Entdecken, Tab, 2 von 5" },
    title: { en: "Explore is not built yet", de: "Entdecken gibt es noch nicht" },
  },
  {
    url: "/create",
    tab: { en: "Create", de: "Erstellen" },
    spoken: { en: "Create, tab, 3 of 5", de: "Erstellen, Tab, 3 von 5" },
    title: { en: "Posting is not built yet", de: "Posten geht noch nicht" },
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
    title: {
      en: "Accounts are not in this build yet",
      de: "Konten gibt es in dieser Version noch nicht",
    },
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
  it("leads from the empty feed to Explore", async () => {
    await renderAt(["en-US"]);
    expect(
      screen.getByText("Follow people to see their posts here, newest first."),
    ).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: "Find people in Explore" }));
    expect(screen.getByRole("heading", { name: "Explore is not built yet" })).toBeOnTheScreen();
    expect(screen).toHavePathname("/explore");
  });

  it("shows your story first in the story row, and it leads to Create", async () => {
    await renderAt(["de-DE"]);
    // The visible name is hidden from screen readers. The button label says it.
    expect(screen.getByText("Deine Story", { includeHiddenElements: true })).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: "Zu deiner Story hinzufügen" }));
    expect(screen).toHavePathname("/create");
  });

  it("starts with stories without a logo", async () => {
    await renderAt(["en-US"]);
    expect(screen.queryByRole("img", { name: "Whitespace" })).toBeNull();
    expect(screen.getByTestId("story-own")).toBeOnTheScreen();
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
    expect(screen.getByText("Nothing here yet")).toBeOnTheScreen();
  });

  it("uses the first supported locale in the device's list", async () => {
    await renderAt(["fr-FR", "de-AT"]);
    expect(screen.getByText("Hier ist noch nichts")).toBeOnTheScreen();
  });

  it("lays out left to right for English", async () => {
    await renderAt(["en-US"]);
    expect(screen.getByTestId("i18n-root")).toHaveStyle({ direction: "ltr" });
  });

  it("stays left to right when the device uses an RTL language we do not ship", async () => {
    await renderAt(["ar-EG"]);
    expect(screen.getByText("Nothing here yet")).toBeOnTheScreen();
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
