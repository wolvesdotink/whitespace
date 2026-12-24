import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { BlockedList } from "../../people/BlockedList";

/** The accounts an organisation blocks, at `/organisation-blocks/<organisation id>`. */
export default function OrganisationBlocksRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  const id = Array.isArray(organisation) ? (organisation[0] ?? "") : organisation;
  return <ForAccount>{(api) => <BlockedList key={id} api={api} organisation={id} />}</ForAccount>;
}
