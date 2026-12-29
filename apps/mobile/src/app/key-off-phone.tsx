import { AccountNeeded } from "../components/AccountNeeded";
import { KeyAway } from "../passkeys/KeyAway";
import { PASSKEYS_PATH } from "../passkeys/passkeys";
import { useLeave } from "../people/useLeave";
import { useAccountApi } from "../session/SessionProvider";

/** How the person keeps the key to their account off their phone. "Your passkeys" leads here. */
export default function KeyOffPhoneRoute() {
  const api = useAccountApi();
  const leave = useLeave(PASSKEYS_PATH);
  if (api === null) return <AccountNeeded icon="key" leave={leave} />;
  return <KeyAway key={api.account} api={api} leave={leave} />;
}
