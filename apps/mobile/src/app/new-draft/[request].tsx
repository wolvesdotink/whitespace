import { useLocalSearchParams } from "expo-router";
import { PartDraftScreen } from "../../collaborations/PartDraftScreen";
import { organisationIn } from "../../collaborations/routes";
import { ForAccount } from "../../components/ForAccount";

/** Writes a draft for one part of a request, at `/new-draft/<request id>?part=<its place, from 0>`. */
export default function NewDraftRoute() {
  const params = useLocalSearchParams<{ request: string; part?: string; organisation?: string }>();
  const { request, part } = params;
  const organisation = organisationIn(params);
  const id = Array.isArray(request) ? (request[0] ?? "") : request;
  // Any other text names no part, and the page says so.
  const at = typeof part === "string" && /^\d{1,2}$/.test(part) ? Number(part) : -1;
  return (
    <ForAccount>
      {(api) => (
        <PartDraftScreen
          key={`${id}/${at}/${organisation}`}
          {...{ api, at, organisation }}
          request={id}
        />
      )}
    </ForAccount>
  );
}
