import { AddDevice } from "../approval/AddDevice";
import { AccountNeeded } from "../components/AccountNeeded";
import { DEVICES_PATH } from "../devices/devices";
import { useLeave } from "../people/useLeave";
import { useSession } from "../session/SessionProvider";
import { storesFor } from "../state/accountStores";

/** Lets a new device into the account. The page of the devices leads here. */
export default function AddDeviceRoute() {
  const { state, actions } = useSession();
  const leave = useLeave(DEVICES_PATH);
  const codes = actions.codes();
  if (state.status !== "signed_in" || codes === null) {
    return <AccountNeeded icon="key" leave={leave} />;
  }
  const { api } = state;
  return (
    <AddDevice
      key={api.account}
      api={api}
      codes={codes}
      holdsKey={state.phraseDue}
      onDone={() => {
        void storesFor(api).devices.refresh();
        leave();
      }}
      onBack={leave}
    />
  );
}
