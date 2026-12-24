import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { SupportScreen } from "../../money/SupportScreen";

/** Gives money to this organisation. Its public page leads here. */
export default function SupportOrganisationRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  return (
    <ForAccount>
      {(api) => (
        <SupportScreen key={organisation} api={api} kind="organisation" of={organisation} />
      )}
    </ForAccount>
  );
}
