import { useLocalSearchParams } from "expo-router";
import { PartsScreen } from "../../collaborations/PartsScreen";
import { organisationIn } from "../../collaborations/routes";
import { ForAccount } from "../../components/ForAccount";

/** The parts of one request of the account, at `/request-parts/<request id>`, or with `?organisation=` of that organisation. */
export default function PartsRoute() {
  const params = useLocalSearchParams<{ request: string; organisation?: string }>();
  const { request } = params;
  const organisation = organisationIn(params);
  const id = Array.isArray(request) ? (request[0] ?? "") : request;
  return (
    <ForAccount>
      {(api) => (
        <PartsScreen
          key={`${id}/${organisation}`}
          api={api}
          request={id}
          organisation={organisation}
        />
      )}
    </ForAccount>
  );
}
