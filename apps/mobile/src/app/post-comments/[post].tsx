import { useLocalSearchParams } from "expo-router";
import { CommentsScreen } from "../../comments/CommentsScreen";
import { AccountNeeded } from "../../components/AccountNeeded";
import { useLeave } from "../../people/useLeave";
import { useAccountApi } from "../../session/SessionProvider";

/**
 * The published comments under a post, at `/post-comments/<post id>`. An
 * address for no post id at all gets the same answer as a deleted post.
 */
export default function CommentsRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ post: string }>();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="comments" leave={leave} />;
  const post = Array.isArray(params.post) ? (params.post[0] ?? "") : params.post;
  return <CommentsScreen key={post} api={api} post={post} />;
}
