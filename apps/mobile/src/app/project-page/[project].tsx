import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { ProjectPageScreen } from "../../projects/ProjectPageScreen";

/** The public page of a project, at `/project-page/<project id>`. */
export default function ProjectPageRoute() {
  const { project } = useLocalSearchParams<{ project: string }>();
  const id = Array.isArray(project) ? (project[0] ?? "") : project;
  return <ForAccount>{(api) => <ProjectPageScreen key={id} api={api} id={id} />}</ForAccount>;
}
