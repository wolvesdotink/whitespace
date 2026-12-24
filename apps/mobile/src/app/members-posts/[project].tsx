import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { MembersPostsScreen } from "../../projects/MembersPostsScreen";

/** The posts of a project that only its members read, at `/members-posts/<project id>`. */
export default function MembersPostsRoute() {
  const { project } = useLocalSearchParams<{ project: string }>();
  const id = Array.isArray(project) ? (project[0] ?? "") : project;
  return <ForAccount>{(api) => <MembersPostsScreen key={id} api={api} id={id} />}</ForAccount>;
}
