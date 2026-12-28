import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { PaidScreen } from "../../money/PaidScreen";

/** What this organisation paid for agreed work. Its page for members leads its owners here. */
export default function OrganisationPaidRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  return (
    <ForAccount>
      {(api) => <PaidScreen key={organisation} api={api} organisation={organisation} />}
    </ForAccount>
  );
}
