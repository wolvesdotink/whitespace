import { Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { onProfileAlone, type Post } from "../session/controller";
import { readByOf } from "./pages";

/**
 * On an own post: which pages it is on, and whether only the members of its
 * project or only its author sees it. In a project it says nothing of the
 * profile, where a private one hides the post. With `voice` the author is an
 * organisation the person belongs to.
 */
export function PlacesLine({
  post,
  voice = false,
}: {
  post: Extract<Post, { kind: "text" }>;
  voice?: boolean;
}) {
  const intl = useIntl();
  const { places } = post;
  const readBy = readByOf(post);
  if (places === undefined || (onProfileAlone(places) && readBy !== "author")) return null;
  const { organisation, project, onTimeline } = places;
  const pages =
    organisation === null
      ? project === null
        ? null
        : "project"
      : project === null
        ? "organisation"
        : "both";
  const said = [
    pages && intl.formatMessage({ id: "places.line" }, { pages, profile: String(onTimeline) }),
    readBy === "project" && intl.formatMessage({ id: "places.membersOnly" }),
    readBy === "author" &&
      intl.formatMessage({ id: voice ? "places.voiceNowhere" : "places.nowhere" }),
  ];
  return (
    <View style={{ width: "100%" }} testID="post-places">
      <Text variant="caption" tone="muted">
        {said.filter(Boolean).join(" ")}
      </Text>
    </View>
  );
}
