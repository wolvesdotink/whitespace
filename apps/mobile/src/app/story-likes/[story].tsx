import { useLocalSearchParams } from "expo-router";
import { AccountNeeded } from "../../components/AccountNeeded";
import { pageIdOf } from "../../members/api";
import { VoiceNumbers } from "../../organisations/VoiceNumbers";
import { PeopleList } from "../../people/PeopleList";
import { useLeave } from "../../people/useLeave";
import { useAccountApi } from "../../session/SessionProvider";

/**
 * Who likes one of the account's own live stories, at
 * `/story-likes/<story id>`. Only the viewer of the own stories links here.
 * For any other story, and once it ended, the hub answers that it knows none.
 * With `?organisation=<id>`, how many like a story in its voice, for its
 * members, and how often it was viewed, for its editors and above.
 */
export default function StoryLikersRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ story: string; organisation?: string }>();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="heart" leave={leave} />;
  const story = Array.isArray(params.story) ? (params.story[0] ?? "") : params.story;
  const organisation = pageIdOf(params.organisation);
  if (organisation !== undefined) {
    const key = `${api.account}/${organisation}/${story}`;
    return (
      <VoiceNumbers key={key} api={api} kind="stories" id={story} organisation={organisation} />
    );
  }
  return <PeopleList key={`${api.account}/${story}`} api={api} list="likers" story={story} />;
}
