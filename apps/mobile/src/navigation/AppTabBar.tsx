import { TabBar, type TabBarItem } from "@whitespace/ui";
import { BottomTabBarHeightCallbackContext, type BottomTabBarProps } from "expo-router/js-tabs";
import { useContext } from "react";
import { useIntl } from "react-intl";
import { panelIdOf, TABS, tabIdOf } from "./tabs";

/**
 * Connects the design system's TabBar to the tab navigator. It sends the
 * same `tabPress` event the default bar sends, so screens can still listen
 * for it, and switches tabs unless a listener prevents that.
 *
 * The bar floats over the screens. It reports its height to the navigator,
 * which hands it to the screens, so they can keep their end clear of it.
 * Until it reports, `useTabBarSpace` uses the bar's least height instead of
 * the navigator's guess.
 */
export function AppTabBar({
  state,
  descriptors,
  emitter,
  navigateToTab,
  insets,
}: BottomTabBarProps) {
  const intl = useIntl();
  const setHeight = useContext(BottomTabBarHeightCallbackContext);
  // A route the navigator has not loaded yet has a placeholder descriptor
  // without a route, and the navigator renders nothing for it.
  const mounted = (key: string) => descriptors[key]?.route?.key !== undefined;
  const items: TabBarItem[] = state.routes.flatMap((route) => {
    const tab = TABS.find((t) => t.name === route.name);
    if (tab === undefined) return [];
    return [
      {
        key: route.key,
        label: intl.formatMessage({ id: tab.label }),
        icon: tab.icon,
        tabId: tabIdOf(route.name),
        // The navigator mounts a screen, and with it its panel, the first
        // time its tab opens. Until then the tab names no panel.
        ...(mounted(route.key) && { panelId: panelIdOf(route.name) }),
      },
    ];
  });
  const selected = state.routes[state.index];
  return (
    <TabBar
      testID="tab-bar"
      items={items}
      selectedKey={selected?.key ?? ""}
      bottomInset={insets.bottom}
      {...(setHeight !== undefined && { onHeightChange: setHeight })}
      positionLabel={(item, position, count) =>
        intl.formatMessage({ id: "tabs.position" }, { label: item.label, position, size: count })
      }
      onSelect={(key) => {
        const event = emitter.emit({ type: "tabPress", target: key, canPreventDefault: true });
        if (key !== selected?.key && !event.defaultPrevented) navigateToTab(key);
      }}
    />
  );
}
