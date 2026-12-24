import { useLocalSearchParams } from "expo-router";
import { AccountNeeded } from "../../components/AccountNeeded";
import { PublishedBy } from "../../organisations/PublishedBy";
import { useLeave } from "../../people/useLeave";
import { useAccountApi } from "../../session/SessionProvider";

/**
 * Who published a post in the voice of an organisation, at `/published-by/<post
 * id>?organisation=<id>`, or with `&what=story` a story. The hub answers
 * only owners and admins of the organisation.
 */
export default function PublishedByRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ content: string; organisation: string; what?: string }>();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="user" leave={leave} />;
  const { content, organisation } = params;
  const what = params.what === "story" ? "story" : "post";
  const key = `${api.account}/${organisation}/${what}/${content}`;
  return <PublishedBy key={key} api={api} what={what} id={content} organisation={organisation} />;
}
