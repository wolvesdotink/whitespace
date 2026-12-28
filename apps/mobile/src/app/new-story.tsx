import { useLocalSearchParams } from "expo-router";
import { organisationIn } from "../collaborations/routes";
import { AccountNeeded } from "../components/AccountNeeded";
import { pageIdOf } from "../members/api";
import { PROJECTS_OFFERED } from "../members/offered";
import { useLeave } from "../people/useLeave";
import { useAccountApi } from "../session/SessionProvider";
import { ProjectStoryWriter } from "../stories/ProjectStoryWriter";
import { StoryWriter } from "../stories/StoryWriter";

/**
 * Writes and publishes a story of the signed-in account, at `/new-story`. With
 * `?project=` it shows in that project, and with `&organisation=` it is by
 * that organisation.
 */
export default function NewStoryRoute() {
  const api = useAccountApi();
  const leave = useLeave();
  const params = useLocalSearchParams<{ project?: string; organisation?: string }>();
  if (api === null) return <AccountNeeded icon="user" leave={leave} />;
  const project = PROJECTS_OFFERED ? pageIdOf(params.project) : undefined;
  if (project === undefined) return <StoryWriter key={api.account} api={api} />;
  const organisation = organisationIn(params);
  return (
    <ProjectStoryWriter
      key={`${api.account}/${project}/${organisation}`}
      {...{ api, organisation }}
      id={project}
    />
  );
}
