import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { areaHref } from "../areas/areas";
import { inWords } from "../collections/words";
import { useLinkTo } from "../navigation/useLinkTo";
import { organisationPageHref } from "../organisations/routes";
import { LikeControl, useShown } from "../page/LikeControl";
import { postItem } from "../page/lists";
import { SinglePost } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { likersHref, pageHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { PostMenu } from "../profile/PostMenu";
import { ReportMenu } from "../report/ReportLink";
import type { AccountApi } from "../session/controller";
import { ShareButton } from "../share/ShareButton";
import { type FeedEntry, storesFor } from "../state/accountStores";
import type { ImageStore } from "../state/images";
import { TOPIC_NAMES, topicHref } from "../topics/topics";
import { useSeen } from "../views/useSeen";

/**
 * The post its comments stand under, under a heading of its own: whole, or
 * `null` for one whose author the reader blocks, which it says instead. Links
 * lead to the other posts of its topic and of its place. With
 * the `api` of a signed-in reader, another account's post has the like and
 * the report too, as in the feed. An own highlight has its menu, since no list
 * of posts holds it.
 */
export function PostAbove({
  above,
  images,
  api,
}: {
  above: FeedEntry | null;
  images: ImageStore;
  api?: AccountApi;
}) {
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
        <WholePost entry={above} images={images} api={api} />
      )}
    </View>
  );
}

/** The post with the line of its author. */
function WholePost({
  entry,
  images,
  api,
}: {
  entry: FeedEntry;
  images: ImageStore;
  api: AccountApi | undefined;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const { post } = entry;
  // An author without a profile has the stand-in name here, as in the feed.
  const named = entry.byline.kind === "none" ? ({ kind: "unknown" } as const) : entry.byline;
  const byline = bylineOf(
    named,
    intl,
    (handle) => linkTo(pageHref(handle, post.kind === "text" ? post.author : undefined)),
    (id) => linkTo(organisationPageHref(id)),
  );
  const other = post.kind === "text" && post.author !== api?.account;
  const membersOnly = post.kind === "text" && post.readers === "project";
  const highlight = post.kind === "text" && post.highlight === true;
  // The hub counts no view of a post that not everybody reads.
  useSeen(api, "posts", other && !membersOnly ? post.id : undefined);
  const item = postItem(post, intl, {
    byline,
    menu: (
      <>
        {api !== undefined && other && <Like api={api} post={post.id} />}
        {!membersOnly && <ShareButton post={post.id} />}
        {api !== undefined && other && <ReportMenu postId={post.id} author={byline.name} />}
        {api !== undefined && highlight && !other && <OwnHighlight api={api} post={post.id} />}
      </>
    ),
  });
  const topic = post.kind === "text" ? (post.topic ?? null) : null;
  const area = post.kind === "text" ? (post.area ?? null) : null;
  return item.kind === "text" || item.kind === "post" ? (
    <>
      {membersOnly && (
        <Text tone="muted" testID="members-only">
          {intl.formatMessage({ id: "comments.membersOnly" })}
        </Text>
      )}
      {highlight && (
        <Text testID="highlight-notice">
          {intl.formatMessage({ id: other ? "highlights.page" : "highlights.pageOwn" })}
        </Text>
      )}
      <SinglePost item={item} images={images} />
      {(topic !== null || area !== null) && (
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
          {topic !== null && (
            <PillButton
              label={intl.formatMessage(
                { id: "topic.is" },
                { topic: intl.formatMessage({ id: TOPIC_NAMES[topic] }) },
              )}
              {...linkTo(topicHref(topic))}
            />
          )}
          {area !== null && (
            <PillButton
              label={intl.formatMessage(
                { id: "area.is" },
                { place: inWords(area.name, intl.locale) },
              )}
              {...linkTo(areaHref(area.id))}
            />
          )}
        </View>
      )}
    </>
  ) : (
    <Panel>
      <Text tone="muted">{intl.formatMessage({ id: "timeline.unverified" })}</Text>
    </Panel>
  );
}

function Like({ api, post }: { api: AccountApi; post: string }) {
  const { likes } = storesFor(api);
  useShown(likes, [post]);
  return <LikeControl store={likes} id={post} />;
}

/** The menu of an own highlight. Taking it off deletes the post and leaves its page. */
function OwnHighlight({ api, post }: { api: AccountApi; post: string }) {
  const intl = useIntl();
  const leave = useLeave("/profile");
  const { highlights, announcer } = storesFor(api);
  return (
    <PostMenu
      subject="highlight"
      links={[{ href: likersHref(post), label: intl.formatMessage({ id: "likers.open" }) }]}
      onDelete={async () => {
        const answer = await api.deletePost(post);
        if (!answer.ok) return answer;
        highlights.filter(({ id }) => id !== post);
        announcer.say("highlights.takenOff");
        leave();
        return { ok: true };
      }}
    />
  );
}
