import { useAccountApi } from "../session/SessionProvider";
import { StatementsScreen } from "../statements/StatementsScreen";

/** The statements of reasons about the signed-in account's posts and comments. */
export default function DecisionsScreen() {
  const api = useAccountApi();
  if (api === null) return null;
  return <StatementsScreen key={api.account} api={api} />;
}
