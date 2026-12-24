import { Redirect, useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { GroupScreen } from "../../messages/GroupScreen";
import { MESSAGES_PATH } from "../../messages/routes";

/** What the people of a group wrote, at `/group/<group id>`. */
export default function GroupRoute() {
  const { group } = useLocalSearchParams<{ group: string }>();
  return (
    <ForAccount>
      {(api) =>
        /^[0-9a-f]{64}$/.test(group) ? (
          <GroupScreen key={group} api={api} id={group} />
        ) : (
          <Redirect href={MESSAGES_PATH} />
        )
      }
    </ForAccount>
  );
}
