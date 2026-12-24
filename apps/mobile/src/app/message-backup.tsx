import { ForAccount } from "../components/ForAccount";
import { BackupScreen } from "../messages/BackupScreen";

/** The backup of the messages, at an address no hub route begins with. */
export default function MessageBackupRoute() {
  return <ForAccount>{(api) => <BackupScreen api={api} />}</ForAccount>;
}
