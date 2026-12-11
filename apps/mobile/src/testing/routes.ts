// The app's routes for expo-router's renderRouter in tests. Not a route
// file itself: it sits outside src/app.
import RootLayout from "../app/_layout";
import NotFoundScreen from "../app/+not-found";
import TabsLayout from "../app/(tabs)/_layout";
import CreateScreen from "../app/(tabs)/create";
import ExploreScreen from "../app/(tabs)/explore";
import HomeScreen from "../app/(tabs)/index";
import MessagesScreen from "../app/(tabs)/messages";
import ProfileScreen from "../app/(tabs)/profile";

export const ROUTES = {
  _layout: RootLayout,
  "(tabs)/_layout": TabsLayout,
  "(tabs)/index": HomeScreen,
  "(tabs)/explore": ExploreScreen,
  "(tabs)/create": CreateScreen,
  "(tabs)/messages": MessagesScreen,
  "(tabs)/profile": ProfileScreen,
  "+not-found": NotFoundScreen,
};
