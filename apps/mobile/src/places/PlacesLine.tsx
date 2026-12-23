import { Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import type { PostPlaces } from "../session/controller";
import { showsNowhere } from "./pages";

/**
 * On an own post: which pages it is on, or that nobody else sees it. In a
 * project it says nothing of the rest: a private one hides the post there,
 * and the list of the own posts does not say which project is private.
 */
export function PlacesLine({ places }: { places: PostPlaces | undefined }) {
  const intl = useIntl();
  if (places === undefined) return null;
  const { organisation, project, onTimeline } = places;
  if (organisation === null && project === null && onTimeline) return null;
  return (
    <View style={{ width: "100%" }} testID="post-places">
      <Text variant="caption" tone="muted">
        {showsNowhere(places)
          ? intl.formatMessage({ id: "places.nowhere" })
          : intl.formatMessage(
              { id: "places.line" },
              {
                pages:
                  organisation === null ? "project" : project === null ? "organisation" : "both",
                profile: String(onTimeline),
              },
            )}
      </Text>
    </View>
  );
}
