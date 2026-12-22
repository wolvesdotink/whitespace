import { useLocalSearchParams } from "expo-router";
import { HiddenCommentsScreen } from "../../comments/HiddenCommentsScreen";
import { AccountNeeded } from "../../components/AccountNeeded";
import { useLeave } from "../../people/useLeave";
import { useAccountApi } from "../../session/SessionProvider";

/**
 * The comments the account hid under its post, at `/hidden-comments/<post
 * id>`. Only the post's comments screen links here, for its author. An
 * address for another account's post, or for no post id at all, gets the
 * same answer as a deleted post: the hub answers only the post's author.
 */
export default function HiddenCommentsRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ post: string }>();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="comments" leave={leave} />;
  const post = Array.isArray(params.post) ? (params.post[0] ?? "") : params.post;
  return <HiddenCommentsScreen key={`${api.account}/${post}`} api={api} post={post} />;
}
