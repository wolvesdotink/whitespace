import { IconButton } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { useLinkTo } from "../navigation/useLinkTo";
import { commentsHref } from "../people/routes";

/**
 * The way from a post to its comments: a link with an icon. It shows no
 * number and no sign of whether the post has comments, since the hub serves
 * no count and counts are only for their owner. `author` is the post's
 * account, where the screen knows it.
 */
export function CommentsLink({ postId, author }: { postId: string; author?: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <IconButton
      testID="comments-link"
      icon="comments"
      label={intl.formatMessage({ id: "comments.open" })}
      {...linkTo(commentsHref(postId, author))}
    />
  );
}
