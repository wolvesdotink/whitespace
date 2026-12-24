import { useLocalSearchParams } from "expo-router";
import { AccountNeeded } from "../../components/AccountNeeded";
import { pageIdOf } from "../../members/api";
import { VoiceNumbers } from "../../organisations/VoiceNumbers";
import { PeopleList } from "../../people/PeopleList";
import { useLeave } from "../../people/useLeave";
import { useAccountApi } from "../../session/SessionProvider";

/**
 * Who likes one of the account's own posts, at `/likes/<post id>`, with how
 * many do. Only the post on the own profile links here. An address typed by
 * hand for another account's post, or for no post id at all, gets the same
 * answer as a deleted post: the hub answers only the post's author. With
 * `?organisation=<id>`, how many like a post in its voice, for its members.
 */
export default function LikersRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ post: string; organisation?: string }>();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="heart" leave={leave} />;
  const post = Array.isArray(params.post) ? (params.post[0] ?? "") : params.post;
  const organisation = pageIdOf(params.organisation);
  if (organisation !== undefined) {
    const key = `${api.account}/${organisation}/${post}`;
    return <VoiceNumbers key={key} api={api} kind="posts" id={post} organisation={organisation} />;
  }
  return <PeopleList key={`${api.account}/${post}`} api={api} list="likers" post={post} />;
}
