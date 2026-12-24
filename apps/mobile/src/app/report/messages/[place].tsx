import { Redirect, useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../../components/ForAccount";
import { ReportMessagesScreen } from "../../../messages/ReportMessagesScreen";
import { MESSAGES_PATH } from "../../../messages/routes";

/**
 * The form that reports messages, at `/report/messages/<account id>` those of
 * the account to this one, and at `/report/messages/<group id>` those in a group.
 */
export default function ReportMessagesRoute() {
  const { place } = useLocalSearchParams<{ place: string }>();
  const group = /^[0-9a-f]{64}$/.test(place);
  return (
    <ForAccount>
      {(api) =>
        group || (/^[0-9a-f]{32}$/.test(place) && place !== api.account) ? (
          <ReportMessagesScreen key={place} api={api} place={place} other={group ? null : place} />
        ) : (
          <Redirect href={MESSAGES_PATH} />
        )
      }
    </ForAccount>
  );
}
