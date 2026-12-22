import { NotificationsScreen } from "../notifications/NotificationsScreen";
import { useAccountApi } from "../session/SessionProvider";

/** The signed-in account's notifications, at an address no hub route begins with. */
export default function NotificationsRoute() {
  const api = useAccountApi();
  if (api === null) return null;
  return <NotificationsScreen key={api.account} api={api} />;
}
