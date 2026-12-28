import { useLocalSearchParams } from "expo-router";
import { PartsScreen } from "../../collaborations/PartsScreen";
import { FromProvider } from "../../money/FromProvider";
import { leftToPay } from "../../money/leaveFor";
import { PaymentScreen } from "../../money/PaymentPart";

/**
 * Where the payment provider sends the browser back from a payment: a support, or a part of signed
 * terms. The account screen leads here with `of`, to the support alone.
 */
export default function PaidRoute() {
  const { of } = useLocalSearchParams<{ of?: string }>();
  const part = of === undefined ? leftToPay() : undefined;
  return (
    <FromProvider>
      {(api) =>
        part === undefined ? (
          <PaymentScreen key={api.account} api={api} />
        ) : (
          <PartsScreen
            key={api.account}
            api={api}
            request={part.request}
            organisation={part.organisation}
            paidFor={part.at}
          />
        )
      }
    </FromProvider>
  );
}
