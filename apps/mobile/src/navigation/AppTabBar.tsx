import { TabBar, type TabBarItem } from "@whitespace/ui";
import type { BottomTabBarProps } from "expo-router/js-tabs";
import { useContext, useEffect, useSyncExternalStore } from "react";
import { useIntl } from "react-intl";
import { useNewMark } from "../notifications/useNewMark";
import { useAccountApi } from "../session/SessionProvider";
import { panelIdOf, TABS, tabIdOf } from "./tabs";
import { TabBarMinimizerContext } from "./useTabBarScroll";

/**
 * Connects the design system's TabBar to the tab navigator. It sends the
 * same `tabPress` event the default bar sends, so screens can still listen
 * for it, and switches tabs unless a listener prevents that.
 *
 * The bar floats over the screens. It reports its height through
 * `onHeightChange`, and the tabs layout hands it to the screens, so they can
 * keep their end clear of it. See `useTabBarSpace`.
 *
 * It takes its form from the tabs layout's minimizer, which the screens'
 * scrolling drives through `useTabBarScroll`. Opening another tab grows the
 * bar, and so does a press on the compact bar.
 */
export function AppTabBar({
  state,
  descriptors,
  emitter,
  navigateToTab,
  insets,
  onHeightChange,
}: BottomTabBarProps & { onHeightChange: (height: number) => void }) {
  const intl = useIntl();
  const selected = state.routes[state.index];
  const fresh = useNewMark(useAccountApi(), selected?.name);
  // A route the navigator has not loaded yet has a placeholder descriptor
  // without a route, and the navigator renders nothing for it.
  const mounted = (key: string) => descriptors[key]?.route?.key !== undefined;
  const items: TabBarItem[] = state.routes.flatMap((route) => {
    const tab = TABS.find((t) => t.name === route.name);
    if (tab === undefined) return [];
    const mark = fresh && tab.name === "profile";
    return [
      {
        key: route.key,
        label: intl.formatMessage({ id: mark ? "tabs.profileNew" : tab.label }),
        icon: tab.icon,
        mark,
        apart: "apart" in tab,
        tabId: tabIdOf(route.name),
        // The navigator mounts a screen, and with it its panel, the first
        // time its tab opens. Until then the tab names no panel.
        ...(mounted(route.key) && { panelId: panelIdOf(route.name) }),
      },
    ];
  });
  const minimizer = useContext(TabBarMinimizerContext);
  const compact = useSyncExternalStore(
    minimizer?.subscribe ?? noSubscription,
    minimizer?.compact ?? alwaysFull,
  );
  const selectedName = selected?.name;
  useEffect(() => {
    if (selectedName !== undefined) minimizer?.select(selectedName);
  }, [minimizer, selectedName]);
  return (
    <TabBar
      testID="tab-bar"
      items={items}
      selectedKey={selected?.key ?? ""}
      bottomInset={insets.bottom}
      onHeightChange={onHeightChange}
      compact={compact}
      onExpand={() => minimizer?.expand()}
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

const noSubscription = () => () => {};
const alwaysFull = () => false;
