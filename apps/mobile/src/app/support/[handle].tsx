import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { SupportScreen } from "../../money/SupportScreen";

/** Gives money to the account with this handle. Its page leads here. */
export default function SupportRoute() {
  const { handle } = useLocalSearchParams<{ handle: string }>();
  return (
    <ForAccount>
      {(api) => <SupportScreen key={handle} api={api} kind="person" of={handle} />}
    </ForAccount>
  );
}
