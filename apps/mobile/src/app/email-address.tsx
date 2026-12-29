import { AccountNeeded } from "../components/AccountNeeded";
import { EmailScreen } from "../email/EmailScreen";
import { useLeave } from "../people/useLeave";
import { useSession } from "../session/SessionProvider";

/** The email address of the account. The account screen leads here. */
export default function EmailRoute() {
  const { state } = useSession();
  const leave = useLeave("/account");
  if (state.status !== "signed_in") return <AccountNeeded icon="key" leave={leave} />;
  return <EmailScreen key={state.record} api={state.api} holdsKey={state.phraseDue} />;
}
