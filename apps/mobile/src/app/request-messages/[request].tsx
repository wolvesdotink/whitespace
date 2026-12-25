import { useLocalSearchParams } from "expo-router";
import { organisationIn } from "../../collaborations/routes";
import { ThreadScreen } from "../../collaborations/ThreadScreen";
import { ForAccount } from "../../components/ForAccount";

/** Who writes to whom about one request, at `/request-messages/<request id>`, or with `?organisation=` for that organisation. */
export default function ThreadRoute() {
  const params = useLocalSearchParams<{ request: string; organisation?: string }>();
  const { request } = params;
  const organisation = organisationIn(params);
  return (
    <ForAccount>
      {(api) => (
        <ThreadScreen
          key={`${request}/${organisation}`}
          api={api}
          request={request}
          organisation={organisation}
        />
      )}
    </ForAccount>
  );
}
