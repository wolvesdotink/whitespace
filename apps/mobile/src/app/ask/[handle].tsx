import { useLocalSearchParams } from "expo-router";
import { AskScreen } from "../../collaborations/AskScreen";
import { ForAccount } from "../../components/ForAccount";

/** Asks the account with this handle to work together. Its page leads here. */
export default function AskRoute() {
  const { handle } = useLocalSearchParams<{ handle: string }>();
  return <ForAccount>{(api) => <AskScreen key={handle} api={api} handle={handle} />}</ForAccount>;
}
