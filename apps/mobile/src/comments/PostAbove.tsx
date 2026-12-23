import { Panel, Text, useTheme } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useLinkTo } from "../navigation/useLinkTo";
import { postItem } from "../page/lists";
import { SinglePost } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { ShareButton } from "../share/ShareButton";
import type { FeedEntry } from "../state/accountStores";
import type { ImageStore } from "../state/images";

/**
 * The post its comments stand under, under a heading of its own: whole, or
 * `null` for one whose author the reader blocks, which it says instead.
 */
export function PostAbove({ above, images }: { above: FeedEntry | null; images: ImageStore }) {
  const intl = useIntl();
  const theme = useTheme();
  return (
    <View style={{ gap: theme.space.lg }}>
      <Text variant="title" role="heading">
        {intl.formatMessage({ id: "comments.post" })}
      </Text>
      {above === null ? (
        <Panel>
          <Text tone="muted">{intl.formatMessage({ id: "comments.postBlocked" })}</Text>
        </Panel>
      ) : (
        <WholePost entry={above} images={images} />
      )}
    </View>
  );
}

/** The post with the line of its author. */
function WholePost({ entry, images }: { entry: FeedEntry; images: ImageStore }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { post } = entry;
  // An author without a profile has the stand-in name here, as in the feed.
  const named = entry.byline.kind === "none" ? ({ kind: "unknown" } as const) : entry.byline;
  const byline = bylineOf(named, intl, (handle) =>
    linkTo(pageHref(handle, post.kind === "text" ? post.author : undefined)),
  );
  const item = postItem(post, intl, { byline, menu: <ShareButton post={post.id} /> });
  return item.kind === "text" || item.kind === "post" ? (
    <SinglePost item={item} images={images} />
  ) : (
    <Panel>
      <Text tone="muted">{intl.formatMessage({ id: "timeline.unverified" })}</Text>
    </Panel>
  );
}
