import { FreeSoftware } from "@whitespace/ui";
import { useText } from "../i18n";
import { Heading } from "../screens/Heading";

/** The licences of Whitespace and of the free software in it, signed in or not. */
export default function FreeSoftwareScreen() {
  const t = useText();
  return (
    <>
      <Heading>{t("free_software.title")}</Heading>
      <FreeSoftware
        source={process.env.EXPO_PUBLIC_SOURCE_URL}
        version={process.env.EXPO_PUBLIC_VERSION}
        say={(word, values) => t(`free_software.${word}`, values)}
      />
    </>
  );
}
