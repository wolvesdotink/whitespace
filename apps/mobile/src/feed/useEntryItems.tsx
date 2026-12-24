import { useMemo } from "react";
import { useIntl } from "react-intl";
import { CommentsLink } from "../comments/CommentsLink";
import { useLinkTo } from "../navigation/useLinkTo";
import { organisationPageHref } from "../organisations/routes";
import { LikeControl, useShownPosts } from "../page/LikeControl";
import { postItem } from "../page/lists";
import type { TimelineItem } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import type { PostMenuProps } from "../profile/PostMenu";
import { ReportMenu } from "../report/ReportLink";
import type { AccountApi } from "../session/controller";
import { ShareButton } from "../share/ShareButton";
import { type FeedEntry, storesFor } from "../state/accountStores";

/**
 * The posts of a list that mixes authors, as the timeline shows them: each
 * with its author, its comments and, on another account's post, the like
 * and the report. Only a verified post can be liked: its id is the post the
 * person reads. `menuOf` is what the menu of another account's post offers
 * besides the report, if anything. The account decides about the comments on
 * posts by `voice`, an organisation it is an editor of or above. With
 * `unnamed`, no post has a like control, whose signed request names the
 * posts: the hub would learn who searched for them.
 */
export function useEntryItems(
  api: AccountApi,
  entries: readonly FeedEntry[],
  menuOf?: (post: { id: string; author: string }) => PostMenuProps,
  voice?: string,
  unnamed = false,
): readonly TimelineItem[] {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { likes } = storesFor(api);
  const likeable = useMemo(
    () =>
      entries
        .filter(({ post }) => !unnamed && post.kind === "text" && post.author !== api.account)
        .map((entry) => entry.id),
    [entries, api, unnamed],
  );
  useShownPosts(likes, likeable);
  return useMemo(
    () =>
      entries.map(({ id, post, byline: author }) => {
        if (post.kind !== "text") return postItem(post, intl);
        // An author without a profile has the stand-in name here, not the lists' "no profile".
        const named = author.kind === "none" ? ({ kind: "unknown" } as const) : author;
        const byline = bylineOf(
          named,
          intl,
          (handle) => linkTo(pageHref(handle, post.author)),
          (id) => linkTo(organisationPageHref(id)),
        );
        const own = post.author === api.account;
        return postItem(post, intl, {
          byline,
          menu: (
            <>
              {!own && !unnamed && <LikeControl store={likes} postId={id} />}
              <CommentsLink
                postId={id}
                author={post.author}
                organisation={post.author === voice ? voice : undefined}
              />
              {/* An address is only for a post that everybody reads. */}
              {post.readers !== "project" && <ShareButton post={id} />}
              {!own && (
                <ReportMenu
                  postId={id}
                  author={byline.name}
                  {...menuOf?.({ id, author: post.author })}
                />
              )}
            </>
          ),
        });
      }),
    [entries, intl, linkTo, likes, api, menuOf, voice, unnamed],
  );
}
