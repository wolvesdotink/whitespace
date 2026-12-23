// What the app shows after a drawing error in a page, with the hub's contact
// text in place of the hub.

import { MESSAGES } from "@whitespace/i18n";
import { Stack } from "expo-router";
import { fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { Text } from "react-native";
import { ErrorBoundary } from "../app/_layout";

jest.mock("expo-localization", () => ({ getLocales: () => [{ languageTag: "de-AT" }] }));
jest.mock("../session/config", () => ({
  ...jest.requireActual("../session/config"),
  buildHubSettings: () => ({ url: "https://hub.example", rootKey: "AAAA" }),
}));

const { de } = MESSAGES;

function Faulty(): never {
  throw new Error("secret details");
}

it("says that the page failed, shows the contact points, and opens the start page, not the page again", async () => {
  jest.spyOn(console, "error").mockImplementation(() => {});
  const runs = [{ text: "us", href: "mailto:help@example.org" }];
  const body = {
    language: "de",
    applies_from: "2027-01-01",
    blocks: [{ kind: "paragraph", runs }],
  };
  const headers = { "Content-Type": "application/json" };
  const fetched = jest
    .spyOn(globalThis, "fetch")
    .mockImplementation(async () => new Response(JSON.stringify(body), { headers }));
  // No provider stands around it, as when the root itself fails.
  const _layout = { default: () => <Stack />, ErrorBoundary };
  await renderRouter(
    { _layout, index: () => <Text>start page</Text>, faulty: Faulty },
    { initialUrl: "/faulty" },
  );
  jest.useRealTimers();
  expect(screen.getByRole("alert")).toHaveTextContent(de["drawingError.body"]);
  expect(screen.queryByText(/secret details/)).toBeNull();
  // It tells nobody by itself.
  expect(fetched).not.toHaveBeenCalled();
  await fireEvent.press(screen.getByRole("button", { name: de["legal.contact"] }));
  expect(await screen.findByText("us (help@example.org)")).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: de["drawingError.again"] }));
  expect(await screen.findByText("start page")).toBeOnTheScreen();
  expect(screen.queryByTestId("error-screen")).toBeNull();
});
