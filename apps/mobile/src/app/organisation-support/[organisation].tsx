import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { ReceivedScreen } from "../../money/SupportLists";

/** What this organisation got. Its page for members leads its owners here. */
export default function OrganisationSupportRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  return (
    <ForAccount>
      {(api) => <ReceivedScreen key={organisation} api={api} organisation={organisation} />}
    </ForAccount>
  );
}
