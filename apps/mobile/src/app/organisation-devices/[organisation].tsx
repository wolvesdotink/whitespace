import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { VoiceDevicesScreen } from "../../voice/VoiceDevicesScreen";

/** The devices that can post as an organisation, at `/organisation-devices/<organisation id>`. */
export default function OrganisationDevicesRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  const id = Array.isArray(organisation) ? (organisation[0] ?? "") : organisation;
  return <ForAccount>{(api) => <VoiceDevicesScreen key={id} api={api} id={id} />}</ForAccount>;
}
