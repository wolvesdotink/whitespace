import { FreeSoftware } from "@whitespace/ui";
import { useText } from "../i18n";
import { Heading } from "../screens/Heading";

/** The licences of Whitespace and of the free software in it, signed in or not. */
export default function FreeSoftwareScreen() {
  const t = useText();
  return (
    <>
      <Heading>{t("free_software.title")}</Heading>
      <FreeSoftware say={(word) => t(`free_software.${word}`)} />
    </>
  );
}
