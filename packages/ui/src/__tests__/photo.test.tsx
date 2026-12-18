// A photo keeps the box of its signed ratio from the first render, fills it
// with the hub's hints or a calm tone until the image is there, and says in
// words why an image is missing, without announcing it.

import { fireEvent, screen } from "@testing-library/react-native";
import type { ReactElement } from "react";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { Photo } from "../components/Photo";
import { PHONE_METRICS, renderWithTheme, SETUPS } from "../test-utils";
import { ThemeProvider } from "../theme/ThemeProvider";
import { palettes, SURFACES } from "../tokens/colors";
import { radius } from "../tokens/scale";

const BLUR = "LEHV6nWB2yk8pyo0adR*.7kCMdnj";
const hidden = { includeHiddenElements: true };

/** The address an image part of the photo draws, as expo-image hands it to its view. */
function sourceOf(testID: string): string | undefined {
  const sources: unknown = screen.getByTestId(testID, hidden).props["source"];
  return Array.isArray(sources) ? (sources[0] as { uri?: string } | undefined)?.uri : undefined;
}

/** The same tree `renderWithTheme` draws, for `rerender`. */
const themed = (ui: ReactElement) => (
  <SafeAreaProvider initialMetrics={PHONE_METRICS}>
    <ThemeProvider>{ui}</ThemeProvider>
  </SafeAreaProvider>
);

it("keeps the frame's ratio and size from the first render to the image", async () => {
  const view = await renderWithTheme(
    <Photo ratio={4 / 5} maxHeight={500} label="A lake at dawn." testID="photo" />,
  );
  const frame = {
    width: "100%",
    aspectRatio: 4 / 5,
    maxWidth: 400,
    alignSelf: "center",
  } as const;
  expect(screen.getByTestId("photo")).toHaveStyle(frame);
  expect(screen.queryByTestId("photo-bytes", hidden)).toBeNull();
  await view.rerender(
    themed(
      <Photo
        ratio={4 / 5}
        maxHeight={500}
        label="A lake at dawn."
        uri="blob:photo"
        testID="photo"
      />,
    ),
  );
  expect(screen.getByTestId("photo")).toHaveStyle(frame);
  expect(sourceOf("photo-bytes")).toBe("blob:photo");
});

it("draws an image smaller than its frame at its own size, centred on the placeholder's colour without the blur", async () => {
  const photo = (size: { width: number; height: number }) => (
    <Photo
      ratio={1}
      maxHeight={500}
      label="A small icon."
      uri="blob:small"
      size={size}
      placeholder={{ blurhash: BLUR, color: "#6b7a5e" }}
      testID="photo"
    />
  );
  const view = await renderWithTheme(photo({ width: 64, height: 64 }));
  await fireEvent(screen.getByTestId("photo-image", hidden), "layout", {
    nativeEvent: { layout: { x: 0, y: 0, width: 328, height: 328 } },
  });
  // The frame keeps the size of its signed ratio.
  expect(screen.getByTestId("photo")).toHaveStyle({ width: "100%", aspectRatio: 1, maxWidth: 500 });
  expect(screen.getByTestId("photo-image", hidden)).toHaveStyle({
    alignItems: "center",
    justifyContent: "center",
    backgroundColor: "#6b7a5e",
  });
  expect(screen.getByTestId("photo-bytes", hidden)).toHaveStyle({
    width: 64,
    height: 64,
    maxWidth: "100%",
    maxHeight: "100%",
  });
  expect(screen.queryByTestId("photo-placeholder", hidden)).toBeNull();
  // An image as large as the frame covers it, with the blur behind.
  await view.rerender(themed(photo({ width: 1000, height: 1000 })));
  expect(screen.getByTestId("photo-bytes", hidden)).toHaveStyle({ maxWidth: "100%" });
  expect(screen.getByTestId("photo-placeholder", hidden)).toBeTruthy();
});

it("fills the frame with an image whose size it was not told", async () => {
  await renderWithTheme(<Photo ratio={1} label="A lake." uri="blob:lake" testID="photo" />);
  expect(screen.getByTestId("photo-bytes", hidden)).toHaveStyle({
    position: "absolute",
    top: 0,
    left: 0,
    right: 0,
    bottom: 0,
  });
});

it("names the photo by its label and keeps the image out of the accessibility tree", async () => {
  await renderWithTheme(<Photo ratio={1} label="A lake at dawn." uri="blob:photo" testID="p" />);
  const image = screen.getByRole("img", { name: "A lake at dawn." });
  expect(image).toHaveStyle({ borderRadius: radius.card, overflow: "hidden" });
  expect(screen.getByTestId("p-bytes", hidden).props["accessible"]).toBe(false);
});

it("swaps the placeholder for the image at once, with no fade for Reduce Motion to remove", async () => {
  await renderWithTheme(
    <Photo ratio={1} label="x" uri="blob:photo" placeholder={{ blurhash: BLUR }} testID="p" />,
  );
  // expo-image fades by its `transition`; null draws each layer at once.
  expect(screen.getByTestId("p-bytes", hidden).props["transition"]).toBeNull();
  expect(screen.getByTestId("p-placeholder", hidden).props["transition"]).toBeNull();
});

it("draws the blurhash over the dominant colour until the image is there, and keeps both behind it", async () => {
  const view = await renderWithTheme(
    <Photo
      ratio={16 / 9}
      label="x"
      placeholder={{ blurhash: BLUR, color: "#7a4e2d" }}
      testID="p"
    />,
  );
  expect(screen.getByRole("img")).toHaveStyle({ backgroundColor: "#7a4e2d" });
  const source = sourceOf("p-placeholder") ?? "";
  expect(source.startsWith("data:image/bmp;base64,")).toBe(true);
  const bmp = Buffer.from(source.split(",")[1] ?? "", "base64");
  // 32 pixels on the long side, 18 on the short one at 16:9.
  expect([bmp.readInt32LE(18), bmp.readInt32LE(22)]).toEqual([32, 18]);
  await view.rerender(
    themed(
      <Photo
        ratio={16 / 9}
        label="x"
        placeholder={{ blurhash: BLUR, color: "#7a4e2d" }}
        uri="blob:photo"
        testID="p"
      />,
    ),
  );
  expect(screen.getByTestId("p-placeholder", hidden)).toBeTruthy();
  expect(screen.getByTestId("p-bytes", hidden)).toBeTruthy();
});

describe.each(SETUPS)("in $scheme, $direction", (setup) => {
  it.each([
    ["no hints", undefined],
    ["a malformed blurhash and colour", { blurhash: "not a hash", color: "red" }],
  ])("fills the frame with a calm tone of its surface for %s", async (_, placeholder) => {
    await renderWithTheme(
      <Photo ratio={1} label="x" {...(placeholder !== undefined && { placeholder })} testID="p" />,
      setup,
    );
    const hairline = palettes[setup.scheme][SURFACES.frame.hairline];
    expect(screen.getByRole("img")).toHaveStyle({ backgroundColor: hairline });
    expect(screen.queryByTestId("p-placeholder", hidden)).toBeNull();
  });
});

it("shows words and a way on in place of the image, with no hint or image behind them", async () => {
  const onPress = jest.fn();
  await renderWithTheme(
    <Photo
      ratio={1}
      label="A lake at dawn."
      placeholder={{ blurhash: BLUR, color: "#7a4e2d" }}
      uri="blob:photo"
      message={{ text: "Couldn't load this image.", action: { label: "Try again", onPress } }}
      testID="p"
    />,
  );
  expect(screen.queryByTestId("p-placeholder", hidden)).toBeNull();
  expect(screen.queryByTestId("p-bytes", hidden)).toBeNull();
  const words = screen.getByText("Couldn't load this image.");
  // Not a live region: a list that scrolls past many would read each out.
  expect(words.props["role"]).toBeUndefined();
  expect(words.props["aria-live"]).toBeUndefined();
  fireEvent.press(screen.getByRole("button", { name: "Try again" }));
  expect(onPress).toHaveBeenCalledTimes(1);
  expect(screen.getByRole("img", { name: "A lake at dawn." })).toBeTruthy();
});

it("takes a ratio that is not a positive number as square", async () => {
  await renderWithTheme(<Photo ratio={Number.NaN} label="x" testID="p" />);
  expect(screen.getByTestId("p")).toHaveStyle({ aspectRatio: 1 });
});
