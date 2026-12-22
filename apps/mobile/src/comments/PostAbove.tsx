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

/** The post its comments stand under, whole, with a heading and the line of its author. */
export function PostAbove({ above, images }: { above: FeedEntry; images: ImageStore }) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const { post } = above;
  // An author without a profile has the stand-in name here, as in the feed.
  const named = above.byline.kind === "none" ? ({ kind: "unknown" } as const) : above.byline;
  const byline = bylineOf(named, intl, (handle) =>
    linkTo(pageHref(handle, post.kind === "text" ? post.author : undefined)),
  );
  const item = postItem(post, intl, { byline, menu: <ShareButton post={post.id} /> });
  return (
    <View style={{ gap: theme.space.lg }}>
      <Text variant="title" role="heading">
        {intl.formatMessage({ id: "comments.post" })}
      </Text>
      {item.kind === "text" || item.kind === "post" ? (
        <SinglePost item={item} images={images} />
      ) : (
        <Panel>
          <Text tone="muted">{intl.formatMessage({ id: "timeline.unverified" })}</Text>
        </Panel>
      )}
    </View>
  );
}
