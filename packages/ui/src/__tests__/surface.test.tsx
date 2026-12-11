import { act, fireEvent, screen } from "@testing-library/react-native";
import type { ReactElement } from "react";
import { View } from "react-native";
import { IconButton } from "../components/IconButton";
import { Panel } from "../components/Panel";
import { Pill } from "../components/Pill";
import { Screen } from "../components/Screen";
import { Text } from "../components/Text";
import { Icon } from "../icons/Icon";
import { Logo } from "../Logo";
import { renderWithTheme } from "../test-utils";
import { SurfaceProvider } from "../theme/surface";
import { type ColorScheme, palettes, SURFACES, type Surface } from "../tokens/colors";

type HostNode = { props: Record<string, unknown>; children: (HostNode | string)[] };

/**
 * A prop of the first element at or under a test ID that has it, depth first.
 * With `key`, it reads that key of an object prop, such as a style.
 */
function findProp(id: string, prop: string, key?: string): unknown {
  const visit = (node: HostNode | string): unknown => {
    if (typeof node === "string") return undefined;
    const value = node.props[prop];
    const found = key === undefined ? value : (value as Record<string, unknown> | undefined)?.[key];
    if (found !== undefined) return found;
    for (const child of node.children) {
      const found = visit(child);
      if (found !== undefined) return found;
    }
    return undefined;
  };
  const found = visit(
    screen.getByTestId(id, { includeHiddenElements: true }) as unknown as HostNode,
  );
  if (found === undefined) throw new Error(`No ${prop} under ${id}`);
  return found;
}

/** The foreground colour each component drew with. */
function foregrounds(prefix: string) {
  return {
    text: findProp(`${prefix}-text`, "style", "color"),
    muted: findProp(`${prefix}-muted`, "style", "color"),
    icon: findProp(`${prefix}-icon`, "color"),
    button: findProp(`${prefix}-button`, "color"),
    logo: findProp(`${prefix}-logo`, "stroke"),
  };
}

/** What `foregrounds` should return on a surface. */
function expected(scheme: ColorScheme, surface: Surface) {
  const colors = palettes[scheme];
  const { foreground, muted } = SURFACES[surface];
  return {
    text: colors[foreground],
    muted: colors[muted],
    icon: colors[foreground],
    button: colors[foreground],
    logo: colors[foreground],
  };
}

/** One of each component that reads the surface, with test IDs under a prefix. */
function Sample({ id }: { id: string }) {
  return (
    <>
      <Text testID={`${id}-text`}>Text</Text>
      <Text testID={`${id}-muted`} tone="muted">
        Muted
      </Text>
      <Icon name="heart" decorative testID={`${id}-icon`} />
      <IconButton icon="close" label={`${id} close`} onPress={() => {}} testID={`${id}-button`} />
      {/* Logo takes no test ID, so a plain view wraps it. */}
      <View testID={`${id}-logo`}>
        <Logo size={48} />
      </View>
    </>
  );
}

const PILL = "Pill";

/** The smallest touch event that Pressable accepts. */
const TOUCH = {
  nativeEvent: { touches: [], changedTouches: [], pageX: 0, pageY: 0, timestamp: 0 },
  persist() {},
};

describe.each(["light", "dark"] as const)("in %s", (scheme) => {
  const show = (ui: ReactElement) => renderWithTheme(ui, { scheme });

  it("draws on the frame in the frame's foreground", async () => {
    await show(
      <Screen>
        <Sample id="frame" />
      </Screen>,
    );
    expect(foregrounds("frame")).toEqual(expected(scheme, "frame"));
  });

  it("draws on a panel in the panel's foreground", async () => {
    await show(
      <Screen>
        <Panel>
          <Sample id="panel" />
        </Panel>
      </Screen>,
    );
    expect(foregrounds("panel")).toEqual(expected(scheme, "panel"));
  });

  it("returns to the frame's foreground after a panel closes", async () => {
    await show(
      <Screen>
        <Sample id="before" />
        <Panel>
          <Sample id="inside" />
        </Panel>
        <Sample id="after" />
      </Screen>,
    );
    expect(foregrounds("before")).toEqual(expected(scheme, "frame"));
    expect(foregrounds("inside")).toEqual(expected(scheme, "panel"));
    expect(foregrounds("after")).toEqual(expected(scheme, "frame"));
  });

  it("treats a panel in a panel as a panel", async () => {
    await show(
      <Screen>
        <Panel>
          <Panel>
            <Sample id="nested" />
          </Panel>
        </Panel>
      </Screen>,
    );
    expect(foregrounds("nested")).toEqual(expected(scheme, "panel"));
  });

  it("follows the nearest surface when the frame is set inside a panel", async () => {
    await show(
      <Panel>
        <SurfaceProvider surface="frame">
          <Sample id="inner-frame" />
        </SurfaceProvider>
        <Sample id="outer-panel" />
      </Panel>,
    );
    expect(foregrounds("inner-frame")).toEqual(expected(scheme, "frame"));
    expect(foregrounds("outer-panel")).toEqual(expected(scheme, "panel"));
  });

  it("keeps the scrim colour in a pill on a panel, and the panel's next to it", async () => {
    await show(
      <Screen>
        <Panel>
          <Pill scrim="dark" icon="heart" testID="pill">
            {PILL}
          </Pill>
          <Sample id="beside" />
        </Panel>
      </Screen>,
    );
    const colors = palettes[scheme];
    expect(screen.getByText(PILL)).toHaveStyle({ color: colors.onScrimDark });
    expect(findProp("pill", "color")).toBe(colors.onScrimDark);
    expect(foregrounds("beside")).toEqual(expected(scheme, "panel"));
  });

  it("uses the frame outside any Screen or Panel, as the navigation header does", async () => {
    await show(<Sample id="bare" />);
    expect(foregrounds("bare")).toEqual(expected(scheme, "frame"));
  });

  it.each(["frame", "panel"] as const)(
    "shows the %s's pressed layer on a pressed icon button",
    async (surface) => {
      const Wrap = surface === "frame" ? Screen : Panel;
      await show(
        <Wrap>
          <IconButton icon="close" label="Close" onPress={() => {}} />
        </Wrap>,
      );
      const button = screen.getByRole("button", { name: "Close" });
      expect(button).not.toHaveStyle({ backgroundColor: expect.anything() });
      // Pressable shows the pressed state once the button takes the touch.
      await act(async () => {
        fireEvent(button, "responderGrant", TOUCH);
      });
      expect(button).toHaveStyle({
        backgroundColor: palettes[scheme][SURFACES[surface].pressed],
      });
    },
  );
});
