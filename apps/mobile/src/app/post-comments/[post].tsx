import { useLocalSearchParams } from "expo-router";
import { CommentsScreen } from "../../comments/CommentsScreen";
import { AccountNeeded } from "../../components/AccountNeeded";
import { pageIdOf } from "../../members/api";
import { useLeave } from "../../people/useLeave";
import { useReaderApi } from "../../session/SessionProvider";
import { VisitorPost } from "../../visitor/VisitorPost";

/**
 * A post and its published comments, at `/post-comments/<post id>`,
 * with `?author=<account>` where the link knows the post's author, and
 * `?organisation=<id>` on the way from the page of the organisation that wrote
 * it, for its editors and above. It only offers what they may do; the hub
 * decides. An
 * address for no post id at all gets the same answer as a deleted post.
 */
export default function CommentsRoute() {
  const api = useReaderApi();
  const params = useLocalSearchParams<{
    post: string;
    author?: string;
    organisation?: string;
  }>();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="comments" leave={leave} />;
  const post = Array.isArray(params.post) ? (params.post[0] ?? "") : params.post;
  if (api.account === null) return <VisitorPost key={post} api={api} post={post} />;
  const author = Array.isArray(params.author) ? params.author[0] : params.author;
  return (
    <CommentsScreen
      key={`${api.account}/${post}`}
      api={api}
      post={post}
      {...(author !== undefined && { author })}
      organisation={pageIdOf(params.organisation)}
    />
  );
}
