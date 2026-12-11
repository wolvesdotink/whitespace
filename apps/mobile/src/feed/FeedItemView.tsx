import {
  Avatar,
  excerptOf,
  graphemes,
  MediaCard,
  Pill,
  TEXT_POST_LAYOUT,
  Text,
  TextCard,
  textPostLayout,
  useTheme,
} from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import type { FeedAuthor, FeedItem } from "./types";

export type FeedItemViewProps = {
  item: FeedItem;
  /** Whether a long text post shows its full text. The feed keeps this by item id. */
  expanded?: boolean;
  onToggleExpanded?: () => void;
};

/**
 * One item of the feed: a photo card or a text card. A text post that is cut
 * to an excerpt gets a button that shows the full text in place, until a
 * post detail screen exists.
 */
export function FeedItemView({ item, expanded = false, onToggleExpanded }: FeedItemViewProps) {
  const intl = useIntl();
  const displayName = item.author.displayName.trim() || intl.formatMessage({ id: "feed.unnamed" });
  if (item.kind === "photo") {
    const { photo } = item;
    const short = graphemes(item.caption ?? "").length <= TEXT_POST_LAYOUT.displayMax;
    return (
      <MediaCard
        {...(photo.url !== "" && { uri: photo.url })}
        aspectRatio={photo.width / photo.height}
        dominantColor={photo.dominantColor}
        {...(photo.luminance !== undefined && { luminance: photo.luminance })}
        label={
          photo.alt?.trim() || intl.formatMessage({ id: "feed.photoBy" }, { name: displayName })
        }
        // The overlay holds only the short name pill. The caption can be any
        // length, so it goes below the photo, where it is never truncated.
        top={(overlay) => <Pill scrim={overlay.scrim}>{displayName}</Pill>}
        {...(item.caption !== undefined &&
          item.caption.trim() !== "" && {
            caption: (
              <>
                <Text variant={short ? "title" : "body"} align={short ? "center" : "auto"}>
                  {item.caption}
                </Text>
                <Text variant="caption" tone="muted" align={short ? "center" : "auto"}>
                  {intl.formatDate(item.createdAt, { dateStyle: "medium" })}
                </Text>
              </>
            ),
          })}
      />
    );
  }
  const truncated =
    textPostLayout(item.body, item.title) === "article" &&
    excerptOf(item.body, TEXT_POST_LAYOUT.excerptLength) !== item.body.trim();
  return (
    <TextCard
      text={item.body}
      {...(item.title !== undefined && { title: item.title })}
      header={<AuthorLine author={item.author} displayName={displayName} />}
      {...(truncated &&
        onToggleExpanded !== undefined && {
          readMore: {
            label: intl.formatMessage({ id: expanded ? "feed.showLess" : "feed.readMore" }),
            onPress: onToggleExpanded,
            expanded,
          },
        })}
    />
  );
}

function AuthorLine({ author, displayName }: { author: FeedAuthor; displayName: string }) {
  const theme = useTheme();
  return (
    <View style={{ flexDirection: "row", alignItems: "center", gap: theme.space.sm }}>
      <Avatar
        name={author.displayName}
        {...(author.avatarUrl !== undefined && { uri: author.avatarUrl })}
      />
      <View style={{ flexShrink: 1, minWidth: 0 }}>
        <Text variant="label">{displayName}</Text>
      </View>
    </View>
  );
}
