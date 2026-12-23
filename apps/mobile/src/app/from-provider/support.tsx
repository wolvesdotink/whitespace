import { FromProvider } from "../../money/FromProvider";
import { PaymentScreen } from "../../money/PaymentPart";

/** Where the payment provider sends the browser back from a payment. */
export default function PaidRoute() {
  return <FromProvider>{(api) => <PaymentScreen key={api.account} api={api} />}</FromProvider>;
}
