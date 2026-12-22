import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { ProjectScreen } from "../../projects/ProjectScreen";

/** One project of the account, at `/project/<project id>`. */
export default function ProjectRoute() {
  const { project } = useLocalSearchParams<{ project: string }>();
  const id = Array.isArray(project) ? (project[0] ?? "") : project;
  return <ForAccount>{(api) => <ProjectScreen key={id} api={api} id={id} />}</ForAccount>;
}
