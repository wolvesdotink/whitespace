import { useLocalSearchParams } from "expo-router";
import { ObjectionScreen } from "../../collaborations/ObjectionScreen";
import { organisationIn } from "../../collaborations/routes";
import { ForAccount } from "../../components/ForAccount";

/** Objects to one part of a request, or answers that, at `/request-objection/<request id>?part=<its key>`. */
export default function ObjectionRoute() {
  const params = useLocalSearchParams<{ request: string; part?: string; organisation?: string }>();
  const organisation = organisationIn(params);
  const one = (param: string | string[] | undefined) =>
    (Array.isArray(param) ? param[0] : param) ?? "";
  const [request, part] = [one(params.request), one(params.part)];
  return (
    <ForAccount>
      {(api) => (
        <ObjectionScreen
          key={`${request}/${part}/${organisation}`}
          {...{ api, request, part, organisation }}
        />
      )}
    </ForAccount>
  );
}
