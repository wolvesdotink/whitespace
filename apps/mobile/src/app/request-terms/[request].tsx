import { useLocalSearchParams } from "expo-router";
import { organisationIn } from "../../collaborations/routes";
import { TermsScreen } from "../../collaborations/TermsScreen";
import { ForAccount } from "../../components/ForAccount";

/** The terms of one request of the account, at `/request-terms/<request id>`, or with `?organisation=` of that organisation. */
export default function TermsRoute() {
  const params = useLocalSearchParams<{ request: string; organisation?: string }>();
  const { request } = params;
  const organisation = organisationIn(params);
  const id = Array.isArray(request) ? (request[0] ?? "") : request;
  return (
    <ForAccount>
      {(api) => (
        <TermsScreen
          key={`${id}/${organisation}`}
          api={api}
          request={id}
          organisation={organisation}
        />
      )}
    </ForAccount>
  );
}
