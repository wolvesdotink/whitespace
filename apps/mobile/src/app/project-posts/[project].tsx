import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { ProjectPostsScreen } from "../../places/ProjectPostsScreen";

/** The account's own posts in a project, at `/project-posts/<project id>`. */
export default function ProjectPostsRoute() {
  const { project } = useLocalSearchParams<{ project: string }>();
  const id = Array.isArray(project) ? (project[0] ?? "") : project;
  return <ForAccount>{(api) => <ProjectPostsScreen key={id} api={api} id={id} />}</ForAccount>;
}
