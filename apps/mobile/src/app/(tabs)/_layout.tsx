import { Tabs } from "expo-router/js-tabs";
import type { ReactNode } from "react";
import { useIntl } from "react-intl";
import { Platform, View } from "react-native";
import { AppTabBar } from "../../navigation/AppTabBar";
import { panelIdOf, TABS, tabIdOf } from "../../navigation/tabs";

/**
 * The five tabs. The design system draws the bar. The native header stays
 * off, and each screen's title names the browser tab on the web.
 *
 * On the web each screen sits in a tab panel that its tab controls. The
 * navigator still loads a screen the first time its tab opens, and its panel
 * comes with it. The panel is a focus stop, so a keyboard user gets from the
 * tab bar to a screen that holds nothing else to focus. Native platforms get
 * no wrapper.
 */
export default function TabsLayout() {
  const intl = useIntl();
  return (
    <Tabs
      screenOptions={{ headerShown: false }}
      tabBar={(props) => <AppTabBar {...props} />}
      {...(Platform.OS === "web" && { screenLayout: TabPanel })}
    >
      {TABS.map((tab) => (
        <Tabs.Screen
          key={tab.name}
          name={tab.name}
          options={{ title: intl.formatMessage({ id: tab.label }) }}
        />
      ))}
    </Tabs>
  );
}

function TabPanel({ route, children }: { route: { name: string }; children: ReactNode }) {
  return (
    <View
      role="tabpanel"
      id={panelIdOf(route.name)}
      aria-labelledby={tabIdOf(route.name)}
      tabIndex={0}
      style={{ flex: 1 }}
    >
      {children}
    </View>
  );
}
