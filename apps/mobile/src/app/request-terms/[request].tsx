import { useLocalSearchParams } from "expo-router";
import { TermsScreen } from "../../collaborations/TermsScreen";
import { ForAccount } from "../../components/ForAccount";

/** The terms of one request of the account, at `/request-terms/<request id>`. */
export default function TermsRoute() {
  const { request } = useLocalSearchParams<{ request: string }>();
  const id = Array.isArray(request) ? (request[0] ?? "") : request;
  return <ForAccount>{(api) => <TermsScreen key={id} api={api} request={id} />}</ForAccount>;
}
