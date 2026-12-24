import { Redirect, useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { GroupMembersScreen } from "../../messages/GroupMembersScreen";
import { MESSAGES_PATH } from "../../messages/routes";

/** Who is in a group, at `/group-members/<group id>`. */
export default function GroupMembersRoute() {
  const { group } = useLocalSearchParams<{ group: string }>();
  return (
    <ForAccount>
      {(api) =>
        /^[0-9a-f]{64}$/.test(group) ? (
          <GroupMembersScreen key={group} api={api} id={group} />
        ) : (
          <Redirect href={MESSAGES_PATH} />
        )
      }
    </ForAccount>
  );
}
