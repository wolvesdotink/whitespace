import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { ReceiveScreen } from "../../money/ReceiveScreen";

/** Setting up to receive money for this organisation. Its page for members leads its owners here. */
export default function OrganisationMoneyRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  return (
    <ForAccount>
      {(api) => <ReceiveScreen key={organisation} api={api} organisation={organisation} />}
    </ForAccount>
  );
}
