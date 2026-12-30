import { Platform, Text } from "react-native";

/**
 * A space between two texts of one control, each on its own line. A browser
 * joins them to the name of the control without one: "2Who follows you". It
 * takes no room. A phone pauses between the texts by itself.
 */
export function SpokenSpace() {
  if (Platform.OS !== "web") return null;
  return <Text style={{ position: "absolute" }}> </Text>;
}
