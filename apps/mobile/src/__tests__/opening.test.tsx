import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { AccessibilityInfo, AppState } from "react-native";
import { ROUTES } from "../testing/routes";

jest.mock("expo-localization", () => ({
  useLocales: () => [{ languageTag: "en-US" }],
}));

const opening = () => screen.queryByTestId("opening", { includeHiddenElements: true });

it("mounts the feed and tabs at launch, passes through the first touch and stays dismissed", async () => {
  const preference = jest
    .spyOn(AccessibilityInfo, "isReduceMotionEnabled")
    .mockResolvedValue(false);
  const changes = jest.spyOn(AppState, "addEventListener");
  await renderRouter(ROUTES, { initialUrl: "/" });
  expect(opening()).toBeOnTheScreen();
  expect(screen.queryByTestId("opening")).toBeNull();
  expect(screen.getByRole("button", { name: "Home, tab, 1 of 5" })).toBeOnTheScreen();
  const action = screen.getByText("Find people in Explore");
  await fireEvent(action, "startShouldSetResponderCapture");
  expect(opening()).toBeNull();
  await fireEvent.press(action);
  expect(screen).toHavePathname("/explore");
  const listeners = changes.mock.calls.filter(([event]) => event === "change");
  expect(listeners.length).toBeGreaterThan(0);
  await act(async () => {
    for (const [, listener] of listeners) {
      listener("background");
      listener("active");
    }
  });
  expect(opening()).toBeNull();
  await screen.unmount();
  await renderRouter(ROUTES, { initialUrl: "/" });
  expect(opening()).toBeNull();
  expect(preference).toHaveBeenCalledTimes(1);
});
