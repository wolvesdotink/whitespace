import { Tabs } from "expo-router/js-tabs";
import { useIntl } from "react-intl";
import { AppTabBar } from "../../navigation/AppTabBar";
import { TABS } from "../../navigation/tabs";

/**
 * The five tabs. The design system draws the bar. The native header stays
 * off, and each screen's title names the browser tab on the web.
 */
export default function TabsLayout() {
  const intl = useIntl();
  return (
    <Tabs screenOptions={{ headerShown: false }} tabBar={(props) => <AppTabBar {...props} />}>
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
