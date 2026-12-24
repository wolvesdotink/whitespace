import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { ReceivedScreen } from "../../money/SupportLists";

/** What this project got. Its page for members leads here. */
export default function ProjectSupportRoute() {
  const { project } = useLocalSearchParams<{ project: string }>();
  return (
    <ForAccount>{(api) => <ReceivedScreen key={project} api={api} project={project} />}</ForAccount>
  );
}
