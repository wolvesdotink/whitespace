import { useLocalSearchParams } from "expo-router";
import { HiddenCommentsScreen } from "../../comments/HiddenCommentsScreen";
import { AccountNeeded } from "../../components/AccountNeeded";
import { pageIdOf } from "../../members/api";
import { useLeave } from "../../people/useLeave";
import { useAccountApi } from "../../session/SessionProvider";

/**
 * The comments hidden under the account's post, at `/hidden-comments/<post
 * id>`, or with `?organisation=<id>` under one in its voice, for its editors
 * and above. Only the post's comments screen links here. An
 * address for another account's post, or for no post id at all, gets the
 * same answer as a deleted post: the hub answers only the post's author.
 */
export default function HiddenCommentsRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ post: string; organisation?: string }>();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="comments" leave={leave} />;
  const post = Array.isArray(params.post) ? (params.post[0] ?? "") : params.post;
  return (
    <HiddenCommentsScreen
      key={`${api.account}/${post}`}
      api={api}
      post={post}
      organisation={pageIdOf(params.organisation)}
    />
  );
}
