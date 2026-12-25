import { useLocalSearchParams } from "expo-router";
import { DraftScreen } from "../../collaborations/DraftScreen";
import { organisationIn } from "../../collaborations/routes";
import { ForAccount } from "../../components/ForAccount";

/** One draft of a request, at `/request-draft/<request id>?draft=<its id>`. */
export default function DraftRoute() {
  const params = useLocalSearchParams<{ request: string; draft?: string; organisation?: string }>();
  const organisation = organisationIn(params);
  const one = (param: string | string[] | undefined) =>
    (Array.isArray(param) ? param[0] : param) ?? "";
  const [request, draft] = [one(params.request), one(params.draft)];
  return (
    <ForAccount>
      {(api) => (
        <DraftScreen
          key={`${request}/${draft}/${organisation}`}
          {...{ api, request, draft, organisation }}
        />
      )}
    </ForAccount>
  );
}
