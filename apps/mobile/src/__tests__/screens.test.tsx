import { renderRouter, screen } from "expo-router/testing-library";
import RootLayout from "../app/_layout";
import NotFoundScreen from "../app/+not-found";
import HomeScreen from "../app/index";

let mockLanguageTags: string[] = ["en-US"];

jest.mock("expo-localization", () => ({
  useLocales: () => mockLanguageTags.map((languageTag) => ({ languageTag })),
}));

const routes = { _layout: RootLayout, index: HomeScreen, "+not-found": NotFoundScreen };

async function renderAt(languageTags: string[], initialUrl = "/") {
  mockLanguageTags = languageTags;
  await renderRouter(routes, { initialUrl });
}

describe("home screen", () => {
  it("renders in English", async () => {
    await renderAt(["en-US"]);
    expect(screen.getByText("Welcome to Whitespace")).toBeOnTheScreen();
    expect(screen.getByText("No posts yet")).toBeOnTheScreen();
  });

  it("renders in German", async () => {
    await renderAt(["de-DE"]);
    expect(screen.getByText("Willkommen bei Whitespace")).toBeOnTheScreen();
    expect(screen.getByText("Noch keine Beiträge")).toBeOnTheScreen();
  });

  it("falls back to English for an unsupported locale", async () => {
    await renderAt(["fr-FR"]);
    expect(screen.getByText("Welcome to Whitespace")).toBeOnTheScreen();
  });

  it("uses the first supported locale in the device's list", async () => {
    await renderAt(["fr-FR", "de-AT"]);
    expect(screen.getByText("Willkommen bei Whitespace")).toBeOnTheScreen();
  });

  it("lays out left to right for English", async () => {
    await renderAt(["en-US"]);
    expect(screen.getByTestId("i18n-root")).toHaveStyle({ direction: "ltr" });
  });

  it("stays left to right when the device uses an RTL language we do not ship", async () => {
    await renderAt(["ar-EG"]);
    expect(screen.getByText("Welcome to Whitespace")).toBeOnTheScreen();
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
