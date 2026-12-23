import { render, renderHook, screen } from "@testing-library/react-native";
import { isLoaded, useFonts } from "expo-font";
import * as ReactNative from "react-native";
import { Text } from "../components/Text";
import { ThemeProvider, type ThemeProviderProps, useTheme } from "../theme/ThemeProvider";
import { palettes } from "../tokens/colors";
import { typeface, typeScale } from "../tokens/typography";

jest.mock("expo-font", () => ({ useFonts: jest.fn(), isLoaded: jest.fn(() => false) }));
const mockUseFonts = jest.mocked(useFonts);

beforeEach(() => {
  mockUseFonts.mockReturnValue([false, null]);
});

afterEach(() => {
  jest.restoreAllMocks();
});

/** Renders the theme hook under a provider and returns what it saw. */
async function themeUnder(props: Omit<ThemeProviderProps, "children"> = {}) {
  const { result } = await renderHook(() => useTheme(), {
    wrapper: ({ children }) => <ThemeProvider {...props}>{children}</ThemeProvider>,
  });
  return result.current;
}

describe("ThemeProvider", () => {
  it.each(["light", "dark"] as const)("follows the device when it is %s", async (scheme) => {
    jest.spyOn(ReactNative, "useColorScheme").mockReturnValue(scheme);
    const theme = await themeUnder();
    expect(theme.scheme).toBe(scheme);
    expect(theme.colors).toEqual(palettes[scheme]);
  });

  it("uses light when the device reports no preference", async () => {
    jest.spyOn(ReactNative, "useColorScheme").mockReturnValue(null);
    expect((await themeUnder()).scheme).toBe("light");
  });

  it("lets the caller force a scheme", async () => {
    jest.spyOn(ReactNative, "useColorScheme").mockReturnValue("light");
    expect((await themeUnder({ scheme: "dark" })).scheme).toBe("dark");
  });

  it("loads the typeface in two weights", async () => {
    await render(<ThemeProvider>{null}</ThemeProvider>);
    expect(mockUseFonts).toHaveBeenCalledWith([typeface]);
    expect(typeface.fontDefinitions.map((face) => face.weight)).toEqual([400, 500]);
  });

  it("throws a clear error without a provider", async () => {
    jest.spyOn(console, "error").mockImplementation(() => {});
    await expect(renderHook(() => useTheme())).rejects.toThrow("useTheme needs a ThemeProvider");
  });
});

describe("Text and the typeface", () => {
  const sample = "Sample";

  it("uses the typeface once it has loaded", async () => {
    mockUseFonts.mockReturnValue([true, null]);
    await render(
      <ThemeProvider>
        <Text variant="title">{sample}</Text>
      </ThemeProvider>,
    );
    expect(screen.getByText(sample)).toHaveStyle({
      fontFamily: typeface.fontFamily,
      fontWeight: typeScale.title.fontWeight,
      fontSize: typeScale.title.fontSize,
    });
  });

  it("renders at once in a typeface the app has built in", async () => {
    jest.mocked(isLoaded).mockReturnValueOnce(true);
    await render(
      <ThemeProvider>
        <Text>{sample}</Text>
      </ThemeProvider>,
    );
    expect(screen.getByText(sample)).toHaveStyle({ fontFamily: typeface.fontFamily });
  });

  it("renders in the system font while the typeface loads", async () => {
    mockUseFonts.mockReturnValue([false, null]);
    await render(
      <ThemeProvider>
        <Text variant="title">{sample}</Text>
      </ThemeProvider>,
    );
    const text = screen.getByText(sample);
    expect(text).not.toHaveStyle({ fontFamily: typeface.fontFamily });
    expect(text).toHaveStyle({ fontWeight: typeScale.title.fontWeight });
  });

  // The lock lasts for the JS runtime, which is this test file.
  it("keeps the system face if the font arrives after the opening lifts, also after a remount", async () => {
    const tree = (lockFont: boolean) => (
      <ThemeProvider lockFont={lockFont}>
        <Text>{sample}</Text>
      </ThemeProvider>
    );
    const view = await render(tree(false));
    await view.rerender(tree(true));
    mockUseFonts.mockReturnValue([true, null]);
    await view.rerender(tree(true));
    expect(screen.getByText(sample)).not.toHaveStyle({ fontFamily: typeface.fontFamily });
    await view.unmount();
    await render(tree(true));
    expect(screen.getByText(sample)).not.toHaveStyle({ fontFamily: typeface.fontFamily });
  });

  it("renders in the system font when the typeface fails to load", async () => {
    mockUseFonts.mockReturnValue([false, new Error("font file missing")]);
    await render(
      <ThemeProvider>
        <Text>{sample}</Text>
      </ThemeProvider>,
    );
    expect(screen.getByText(sample)).not.toHaveStyle({ fontFamily: typeface.fontFamily });
  });
});

describe("direction", () => {
  it("follows the prop, so the app can pass the locale's direction", async () => {
    expect((await themeUnder({ direction: "rtl" })).direction).toBe("rtl");
    expect((await themeUnder({ direction: "ltr" })).direction).toBe("ltr");
  });

  it("defaults to the direction React Native started with", async () => {
    expect((await themeUnder()).direction).toBe(ReactNative.I18nManager.isRTL ? "rtl" : "ltr");
  });
});
