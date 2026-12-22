import { ExportScreen } from "../account/ExportScreen";
import { useAccountApi } from "../session/SessionProvider";

/** Exports the signed-in account's data into a file the person keeps. */
export default function ExportDataScreen() {
  const api = useAccountApi();
  if (api === null) return null;
  return <ExportScreen key={api.account} api={api} />;
}
