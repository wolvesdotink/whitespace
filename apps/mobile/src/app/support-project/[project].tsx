import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { SupportScreen } from "../../money/SupportScreen";

/** Gives money to this project. Its public page leads here. */
export default function SupportProjectRoute() {
  const { project } = useLocalSearchParams<{ project: string }>();
  return (
    <ForAccount>
      {(api) => <SupportScreen key={project} api={api} kind="project" of={project} />}
    </ForAccount>
  );
}
