import { useLocalSearchParams } from "expo-router";
import { organisationIn } from "../../collaborations/routes";
import { ForAccount } from "../../components/ForAccount";
import { ProjectScreen } from "../../projects/ProjectScreen";

/** One project of the account, at `/project/<project id>`, or with `?organisation=` for that organisation. */
export default function ProjectRoute() {
  const params = useLocalSearchParams<{ project: string; organisation?: string }>();
  const { project } = params;
  const organisation = organisationIn(params);
  const id = Array.isArray(project) ? (project[0] ?? "") : project;
  return (
    <ForAccount>
      {(api) => (
        <ProjectScreen
          key={`${id}/${organisation}`}
          api={api}
          id={id}
          organisation={organisation}
        />
      )}
    </ForAccount>
  );
}
