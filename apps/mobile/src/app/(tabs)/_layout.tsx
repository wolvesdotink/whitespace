import { useFocusEffect } from "expo-router";
import { Tabs } from "expo-router/js-tabs";
import { type ReactNode, useCallback, useEffect, useMemo, useState } from "react";
import { useIntl } from "react-intl";
import { AppState, Platform, View } from "react-native";
import { AppTabBar } from "../../navigation/AppTabBar";
import { DocumentTitle } from "../../navigation/DocumentTitle";
import { createTabBarMinimizer, type TabBarMinimizer } from "../../navigation/tabBarMinimizer";
import { panelIdOf, TABS, tabIdOf } from "../../navigation/tabs";
import { TabBarMinimizerContext, TabScreenContext } from "../../navigation/useTabBarScroll";
import { TabBarHeightContext } from "../../navigation/useTabBarSpace";

const web = Platform.OS === "web";

/**
 * The five tabs. The design system draws the bar. The native header stays
 * off, and each screen's title names the browser tab on the web.
 *
 * On the web each screen sits in a tab panel that its tab controls. The
 * navigator still loads a screen the first time its tab opens, and its panel
 * comes with it. The panel is a focus stop, so a keyboard user gets from the
 * tab bar to a screen that holds nothing else to focus. Native platforms get
 * no wrapper.
 *
 * On the web the navigator renders the bar before the panels, as its "top"
 * position does, so Tab from the selected tab goes into the panel, as the
 * tabs pattern of WAI-ARIA expects. The bar is absolutely positioned, so it
 * still floats at the bottom of the screen. Native platforms keep the bar
 * after the screens, where the navigator puts a bottom bar.
 *
 * The bar's measured height reaches the screens through
 * `TabBarHeightContext`, on every platform. See `useTabBarSpace`.
 *
 * The bar shrinks while a screen's list scrolls down. The layout holds one
 * minimizer for all tabs and names each screen's tab in `TabScreenContext`,
 * so a list that spreads `useTabBarScroll` changes its own tab's state. The
 * bar grows when the tabs lose focus to a screen pushed over them, and when
 * the app comes back from the background, so the user never returns to a
 * compact bar that no list on screen asked for.
 */
export default function TabsLayout() {
  const intl = useIntl();
  const [barHeight, setBarHeight] = useState(0);
  const [minimizer] = useState(createTabBarMinimizer);
  useFullBarOnReturn(minimizer);
  return (
    <TabBarMinimizerContext value={minimizer}>
      <TabBarHeightContext value={barHeight}>
        <Tabs
          screenOptions={{ headerShown: false, ...(web && { tabBarPosition: "top" }) }}
          tabBar={(props) => <AppTabBar {...props} onHeightChange={setBarHeight} />}
          // The navigator calls this as a function, not as a component, so
          // it returns elements and holds no hooks of its own.
          screenLayout={(props) => (web ? <TabPanel {...props} /> : <TabScreen {...props} />)}
        >
          {TABS.map((tab) => (
            <Tabs.Screen
              key={tab.name}
              name={tab.name}
              options={{ title: intl.formatMessage({ id: tab.label }) }}
            />
          ))}
        </Tabs>
      </TabBarHeightContext>
    </TabBarMinimizerContext>
  );
}

/** Grows the bar when the tabs lose focus and when the app becomes active. */
function useFullBarOnReturn(minimizer: TabBarMinimizer) {
  useFocusEffect(useCallback(() => () => minimizer.expand(), [minimizer]));
  useEffect(() => {
    const subscription = AppState.addEventListener("change", (state) => {
      if (state === "active") minimizer.expand();
    });
    return () => subscription.remove();
  }, [minimizer]);
}

type ScreenLayoutProps = {
  route: { name: string };
  options: { title?: string };
  navigation: { isFocused: () => boolean };
  children: ReactNode;
};

/**
 * Names the screen's tab for `useTabBarScroll`, and tells it whether the
 * screen is on screen. On the web its title names the browser tab. Native
 * screens get no view.
 */
function TabScreen({ route, navigation, options, children }: ScreenLayoutProps) {
  const screen = useMemo(
    () => ({ name: route.name, isFocused: () => navigation.isFocused() }),
    [route.name, navigation],
  );
  return (
    <TabScreenContext value={screen}>
      <DocumentTitle title={options.title}>{children}</DocumentTitle>
    </TabScreenContext>
  );
}

function TabPanel({ route, navigation, options, children }: ScreenLayoutProps) {
  return (
    <View
      role="tabpanel"
      id={panelIdOf(route.name)}
      aria-labelledby={tabIdOf(route.name)}
      tabIndex={0}
      style={{ flex: 1 }}
    >
      <TabScreen route={route} navigation={navigation} options={options}>
        {children}
      </TabScreen>
    </View>
  );
}
