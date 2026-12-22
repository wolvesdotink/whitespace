import { AccountNeeded } from "../components/AccountNeeded";
import { useLeave } from "../people/useLeave";
import { useAccountApi } from "../session/SessionProvider";
import { StoryWriter } from "../stories/StoryWriter";

/** Writes and publishes a text story of the signed-in account, at `/new-story`. */
export default function NewStoryRoute() {
  const api = useAccountApi();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="user" leave={leave} />;
  return <StoryWriter key={api.account} api={api} />;
}
