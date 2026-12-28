import { Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { CopyButton } from "../organisations/CopyButton";
import { mainKeyPlaces } from "./mainKeyPlaces";

/**
 * The code of a main key, and where to find out whether it is the
 * organisation's. The app opens no address of the website by itself, or the
 * website would learn who reads the organisation.
 */
export function CompareMainKey({
  code,
  from,
  website,
}: {
  code: string;
  from: string;
  /** The website that Whitespace names for the organisation, if it does. */
  website: string | null;
}) {
  const intl = useIntl();
  const file = website === null ? null : mainKeyPlaces(website).file;
  return (
    <>
      <Text selectable>{code}</Text>
      {file !== null && (
        <>
          <Text>{intl.formatMessage({ id: "mainKey.compareWebsite" }, { from })}</Text>
          <Text selectable>{file}</Text>
          <CopyButton text={file} copy="organisation.copyFile" share="organisation.shareFile" />
        </>
      )}
      <Text>{intl.formatMessage({ id: "mainKey.comparePerson" }, { from })}</Text>
    </>
  );
}
