import { useLocalSearchParams } from "expo-router";
import { organisationIn } from "../../collaborations/routes";
import { ForAccount } from "../../components/ForAccount";
import { SharesScreen } from "../../money/SharesScreen";

/**
 * Who gets which part of the money of this project. Its page for members leads here, and with
 * `?organisation=` the list of that organisation's projects does.
 */
export default function ProjectSharesRoute() {
  const params = useLocalSearchParams<{ project: string; organisation?: string }>();
  const { project } = params;
  const organisation = organisationIn(params) ?? undefined;
  return (
    <ForAccount>
      {(api) => (
        <SharesScreen key={`${project}/${organisation}`} {...{ api, project, organisation }} />
      )}
    </ForAccount>
  );
}
