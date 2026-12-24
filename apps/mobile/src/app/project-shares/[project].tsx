import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { SharesScreen } from "../../money/SharesScreen";

/** Who gets which part of the money of this project. Its page for members leads here. */
export default function ProjectSharesRoute() {
  const { project } = useLocalSearchParams<{ project: string }>();
  return (
    <ForAccount>{(api) => <SharesScreen key={project} api={api} project={project} />}</ForAccount>
  );
}
