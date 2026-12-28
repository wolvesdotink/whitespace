import { useLocalSearchParams } from "expo-router";
import { organisationIn } from "../../collaborations/routes";
import { AccountNeeded } from "../../components/AccountNeeded";
import { PROJECTS_OFFERED } from "../../members/offered";
import { ROLES } from "../../organisations/api";
import { useLeave } from "../../people/useLeave";
import { isPostId } from "../../session/controller";
import { useAccountApi } from "../../session/SessionProvider";
import { StoriesScreen } from "../../stories/StoriesScreen";

/**
 * An account's live stories, at `/account-stories/<account id>`. An
 * address for no account id at all gets the answer of an account that does
 * not exist, without a request. `?role=` is the role that the way here
 * found the account to have in the organisation whose stories they are. It
 * only offers what the role may do; the hub decides. `?story=` is the story
 * that somebody shared, and the viewer begins with it. The viewer writes none
 * there itself: the browser's history would hold which stories were opened.
 * With `?of=project` the id is a project's, a `role` counts for nothing, and the stories are those in it, with
 * `?organisation=` for whoever acts there for that one.
 */
export default function StoriesRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{
    account: string;
    role?: string;
    story?: string;
    of?: string;
    organisation?: string;
  }>();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="user" leave={leave} />;
  const account = Array.isArray(params.account) ? (params.account[0] ?? "") : params.account;
  const role = ROLES.find((role) => role === params.role) ?? null;
  const inProject = PROJECTS_OFFERED && params.of === "project";
  return (
    <StoriesScreen
      key={`${api.account}/${account}/${inProject}/${organisationIn(params)}`}
      api={api}
      account={account}
      role={inProject ? null : role}
      inProject={inProject}
      organisation={organisationIn(params)}
      {...(params.story !== undefined && isPostId(params.story) && { first: params.story })}
    />
  );
}
