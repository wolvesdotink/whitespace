import { Text } from "@whitespace/ui";
import { Slot } from "expo-router";
import { useDevice } from "../../device/DeviceProvider";
import { useText } from "../../i18n";
import { QueueProvider } from "../../moderation/queue";
import { Heading } from "../../screens/Heading";
import { sectionsFor } from "../../staff/sections";

/**
 * The Moderation section: the queue and each case, for a member whose
 * permissions include `moderate`. Without it, the queue and every case
 * address say so and send nothing.
 */
export default function Moderation() {
  const t = useText();
  const { step } = useDevice();
  if (step.kind !== "signed_in") return null;
  const allowed = sectionsFor(step.me.permissions).some(
    (section) => section.href === "/moderation",
  );
  if (!allowed) {
    return (
      <>
        <Heading>{t("moderation.title")}</Heading>
        <Text>{t("moderation.not_in_role")}</Text>
      </>
    );
  }
  return (
    <QueueProvider client={step.client}>
      <Slot />
    </QueueProvider>
  );
}
