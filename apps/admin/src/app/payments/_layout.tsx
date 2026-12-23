import { Text } from "@whitespace/ui";
import { Slot } from "expo-router";
import { useDevice } from "../../device/DeviceProvider";
import { useText } from "../../i18n";
import { CasesProvider } from "../../payments/cases";
import { Heading } from "../../screens/Heading";
import { sectionsFor } from "../../staff/sections";

/** The Payments section, for a member whose permissions include `enter_costs`. */
export default function Payments() {
  const t = useText();
  const { step } = useDevice();
  if (step.kind !== "signed_in") return null;
  if (!sectionsFor(step.me.permissions).some((section) => section.href === "/payments")) {
    return (
      <>
        <Heading>{t("payments.title")}</Heading>
        <Text>{t("payments.not_in_role")}</Text>
      </>
    );
  }
  return (
    <CasesProvider client={step.client}>
      <Slot />
    </CasesProvider>
  );
}
