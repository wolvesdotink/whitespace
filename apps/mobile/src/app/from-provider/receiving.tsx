import { FromProvider } from "../../money/FromProvider";
import { ReceiveScreen } from "../../money/ReceiveScreen";

/** Where the payment provider sends the browser back from setting up to receive money. */
export default function FromProviderRoute() {
  return <FromProvider>{(api) => <ReceiveScreen key={api.account} api={api} />}</FromProvider>;
}
