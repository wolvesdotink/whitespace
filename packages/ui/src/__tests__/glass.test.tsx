import { act, screen } from "@testing-library/react-native";
import { isGlassEffectAPIAvailable, isLiquidGlassAvailable } from "expo-glass-effect";
import { AccessibilityInfo, Platform } from "react-native";
import { Glass, liquidGlassAvailable } from "../components/Glass";
import { Text } from "../components/Text";
import { renderWithTheme } from "../test-utils";
import { palettes } from "../tokens/colors";

// jest.setup.ts replaces expo-glass-effect, and these are its mock functions.
const liquid = jest.mocked(isLiquidGlassAvailable);
const api = jest.mocked(isGlassEffectAPIAvailable);

type Listener = (value: boolean) => void;
let listener: Listener | undefined;
let reduceTransparency = false;

beforeEach(() => {
  liquid.mockClear();
  liquid.mockReturnValue(true);
  api.mockReturnValue(true);
  reduceTransparency = false;
  listener = undefined;
  jest
    .spyOn(AccessibilityInfo, "isReduceTransparencyEnabled")
    .mockImplementation(() => Promise.resolve(reduceTransparency));
  jest.spyOn(AccessibilityInfo, "addEventListener").mockImplementation((_event, handler) => {
    listener = handler as Listener;
    return { remove: () => {} } as ReturnType<typeof AccessibilityInfo.addEventListener>;
  });
});

afterEach(() => {
  liquid.mockReturnValue(false);
  jest.restoreAllMocks();
});

const onPlatform = (os: typeof Platform.OS) => jest.replaceProperty(Platform, "OS", os);

const show = (scheme: "light" | "dark" = "light") =>
  renderWithTheme(
    <Glass testID="glass">
      <Text testID="label">Label</Text>
    </Glass>,
    { scheme },
  );

/** Liquid Glass has a tint and a glass style. The fallback has neither. */
const isGlass = () => {
  const props: { glassEffectStyle?: unknown } = screen.getByTestId("glass").props;
  return props.glassEffectStyle !== undefined;
};

describe("liquidGlassAvailable", () => {
  it("is true on iOS when the system has Liquid Glass and its API", () => {
    const platform = onPlatform("ios");
    try {
      expect(liquidGlassAvailable()).toBe(true);
    } finally {
      platform.restore();
    }
  });

  it.each(["android", "web"] as const)("is false on %s without asking the module", (os) => {
    const platform = onPlatform(os);
    try {
      expect(liquidGlassAvailable()).toBe(false);
      expect(liquid).not.toHaveBeenCalled();
    } finally {
      platform.restore();
    }
  });

  it("is false on iOS before 26", () => {
    liquid.mockReturnValue(false);
    expect(liquidGlassAvailable()).toBe(false);
  });

  it("is false on an iOS 26 beta without the glass API, which would crash", () => {
    api.mockReturnValue(false);
    expect(liquidGlassAvailable()).toBe(false);
  });

  it("is false when the native module throws", () => {
    liquid.mockImplementation(() => {
      throw new Error("no native module");
    });
    expect(liquidGlassAvailable()).toBe(false);
  });
});

describe("Glass", () => {
  it.each(["light", "dark"] as const)(
    "draws tinted Liquid Glass in the app's %s theme where available",
    async (scheme) => {
      const platform = onPlatform("ios");
      try {
        await show(scheme);
        const glass = screen.getByTestId("glass");
        expect(glass).toHaveProp("glassEffectStyle", "regular");
        expect(glass).toHaveProp("colorScheme", scheme);
        expect(glass).toHaveProp("tintColor", palettes[scheme].glassTint);
        expect(glass).not.toHaveStyle({ backgroundColor: palettes[scheme].panel });
      } finally {
        platform.restore();
      }
    },
  );

  it.each(["android", "web"] as const)("is a solid panel on %s", async (os) => {
    const platform = onPlatform(os);
    try {
      await show("dark");
      expect(isGlass()).toBe(false);
      expect(screen.getByTestId("glass")).toHaveStyle({ backgroundColor: palettes.dark.panel });
    } finally {
      platform.restore();
    }
  });

  it.each(["light", "dark"] as const)(
    "edges the fallback so it stays apart from a panel under it in %s",
    async (scheme) => {
      liquid.mockReturnValue(false);
      await show(scheme);
      const glass = screen.getByTestId("glass");
      expect(glass).toHaveStyle({ borderColor: palettes[scheme].panelHairline, borderWidth: 1 });
      const { style } = glass.props as { style: { boxShadow?: string } };
      expect(style.boxShadow).toContain(palettes[scheme].floatShadow);
    },
  );

  it("is a solid panel on iOS before 26", async () => {
    liquid.mockReturnValue(false);
    await show();
    expect(isGlass()).toBe(false);
    expect(screen.getByTestId("glass")).toHaveStyle({ backgroundColor: palettes.light.panel });
  });

  it("falls back to a solid panel while Reduce Transparency is on", async () => {
    reduceTransparency = true;
    await show();
    expect(isGlass()).toBe(false);
  });

  it("follows Reduce Transparency as the user changes it", async () => {
    await show();
    expect(isGlass()).toBe(true);
    await act(async () => listener?.(true));
    expect(isGlass()).toBe(false);
    await act(async () => listener?.(false));
    expect(isGlass()).toBe(true);
  });

  describe("while the Reduce Transparency lookup is pending", () => {
    /** A lookup the test answers when it chooses. */
    function deferLookup() {
      let resolve: (value: boolean) => void = () => {};
      let reject: (error: Error) => void = () => {};
      const pending = new Promise<boolean>((res, rej) => {
        resolve = res;
        reject = rej;
      });
      jest.spyOn(AccessibilityInfo, "isReduceTransparencyEnabled").mockReturnValue(pending);
      return {
        resolve: (value: boolean) => act(async () => resolve(value)),
        reject: () => act(async () => reject(new Error("lookup failed"))),
      };
    }

    it("shows the fallback until the system answers", async () => {
      deferLookup();
      await show();
      expect(isGlass()).toBe(false);
    });

    it("shows glass once the setting is confirmed off", async () => {
      const lookup = deferLookup();
      await show();
      await lookup.resolve(false);
      expect(isGlass()).toBe(true);
    });

    it("keeps the fallback when the setting is on", async () => {
      const lookup = deferLookup();
      await show();
      await lookup.resolve(true);
      expect(isGlass()).toBe(false);
    });

    it("keeps the fallback when the lookup fails", async () => {
      const lookup = deferLookup();
      await show();
      await lookup.reject();
      expect(isGlass()).toBe(false);
    });

    it.each([true, false])(
      "lets a change event (on: %s) win over a lookup that answers after it",
      async (on) => {
        const lookup = deferLookup();
        await show();
        await act(async () => listener?.(on));
        expect(isGlass()).toBe(!on);
        await lookup.resolve(!on);
        expect(isGlass()).toBe(!on);
      },
    );
  });

  it.each([true, false])(
    "puts its children on the panel surface (glass: %s)",
    async (available) => {
      liquid.mockReturnValue(available);
      await show("dark");
      expect(screen.getByTestId("label")).toHaveStyle({ color: palettes.dark.onPanel });
    },
  );

  it("is round, like the controls it holds", async () => {
    await show();
    expect(screen.getByTestId("glass")).toHaveStyle({ borderRadius: 999 });
  });
});
