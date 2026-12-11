import { TabBar, type TabBarItem } from "@whitespace/ui";
import type { BottomTabBarProps } from "expo-router/js-tabs";
import { useIntl } from "react-intl";
import { TABS } from "./tabs";

/**
 * Connects the design system's TabBar to the tab navigator. It sends the
 * same `tabPress` event the default bar sends, so screens can still listen
 * for it, and switches tabs unless a listener prevents that.
 */
export function AppTabBar({ state, emitter, navigateToTab, insets }: BottomTabBarProps) {
  const intl = useIntl();
  const items: TabBarItem[] = state.routes.flatMap((route) => {
    const tab = TABS.find((t) => t.name === route.name);
    if (tab === undefined) return [];
    return [
      {
        key: route.key,
        label: intl.formatMessage({ id: tab.label }),
        icon: tab.icon,
        ...("primary" in tab && { primary: tab.primary }),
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
      positionLabel={(item, position, count) =>
        intl.formatMessage({ id: "tabs.position" }, { label: item.label, position, count })
      }
      onSelect={(key) => {
        const event = emitter.emit({ type: "tabPress", target: key, canPreventDefault: true });
        if (key !== selected?.key && !event.defaultPrevented) navigateToTab(key);
      }}
    />
  );
}
