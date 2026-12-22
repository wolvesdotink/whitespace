import { ForAccount } from "../components/ForAccount";
import { ProjectsScreen } from "../projects/ProjectsScreen";

/** The account's projects and its open invitations. The account screen leads here. */
export default function ProjectsRoute() {
  return <ForAccount>{(api) => <ProjectsScreen api={api} />}</ForAccount>;
}
