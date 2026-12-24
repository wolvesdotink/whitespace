import { useLocalSearchParams } from "expo-router";
import { AccountNeeded } from "../../components/AccountNeeded";
import { StoryViews } from "../../organisations/StoryViews";
import { useLeave } from "../../people/useLeave";
import { useAccountApi } from "../../session/SessionProvider";

/**
 * How often a story in the voice of an organisation was viewed, at
 * `/story-views/<story id>?organisation=<id>`. The hub answers only editors,
 * admins and owners of the organisation.
 */
export default function StoryViewsRoute() {
  const api = useAccountApi();
  const { story, organisation } = useLocalSearchParams<{ story: string; organisation: string }>();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="user" leave={leave} />;
  const key = `${api.account}/${organisation}/${story}`;
  return <StoryViews key={key} api={api} story={story} organisation={organisation} />;
}
