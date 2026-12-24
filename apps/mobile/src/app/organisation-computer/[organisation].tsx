import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { OWN_COMPUTER_OPEN } from "../../node/open";
import { PhotoComputerScreen } from "../../node/PhotoComputer";
import NotFoundScreen from "../+not-found";

/** The computer for the photos of an organisation, at `/organisation-computer/<organisation id>`, once it is open. */
export default function OrganisationComputerRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  const id = Array.isArray(organisation) ? (organisation[0] ?? "") : organisation;
  if (!OWN_COMPUTER_OPEN) return <NotFoundScreen />;
  return (
    <ForAccount>{(api) => <PhotoComputerScreen key={id} api={api} organisation={id} />}</ForAccount>
  );
}
