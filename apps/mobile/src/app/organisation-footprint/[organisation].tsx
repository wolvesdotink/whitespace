import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { publicCosts } from "../../costs/store";
import { FootprintScreen } from "../../footprint/FootprintScreen";
import { usageReader } from "../../footprint/store";

/** What an organisation stored and what was served from it, at `/organisation-footprint/<organisation id>`. */
export default function OrganisationFootprintRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  const id = Array.isArray(organisation) ? (organisation[0] ?? "") : organisation;
  return (
    <ForAccount>
      {(api) => (
        <FootprintScreen
          key={id}
          voice
          readNode={() => api.readNode(id)}
          read={usageReader(api, id)}
          costs={publicCosts()}
        />
      )}
    </ForAccount>
  );
}
