import { Avatar, MediaCard, Pill, Text, TextCard, useTheme } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import type { FeedAuthor, FeedItem } from "./types";

/** One item of the feed: a photo card or a text card. */
export function FeedItemView({ item }: { item: FeedItem }) {
  const intl = useIntl();
  if (item.kind === "photo") {
    const { photo, author } = item;
    return (
      <MediaCard
        {...(photo.url !== "" && { uri: photo.url })}
        aspectRatio={photo.width / photo.height}
        dominantColor={photo.dominantColor}
        {...(photo.luminance !== undefined && { luminance: photo.luminance })}
        label={
          photo.alt ?? intl.formatMessage({ id: "feed.photoBy" }, { name: author.displayName })
        }
        // The overlay holds only the short name pill. The caption can be any
        // length, so it goes below the photo, where it is never truncated.
        top={(overlay) => <Pill scrim={overlay.scrim}>{author.displayName}</Pill>}
        {...(item.caption !== undefined &&
          item.caption !== "" && {
            caption: <Text variant="body">{item.caption}</Text>,
          })}
      />
    );
  }
  return (
    <TextCard
      text={item.body}
      {...(item.title !== undefined && { title: item.title })}
      header={<AuthorLine author={item.author} />}
    />
  );
}

function AuthorLine({ author }: { author: FeedAuthor }) {
  const theme = useTheme();
  return (
    <View style={{ flexDirection: "row", alignItems: "center", gap: theme.space.sm }}>
      <Avatar
        name={author.displayName}
        {...(author.avatarUrl !== undefined && { uri: author.avatarUrl })}
      />
      <View style={{ flexShrink: 1, minWidth: 0 }}>
        <Text variant="label">{author.displayName}</Text>
      </View>
    </View>
  );
}
