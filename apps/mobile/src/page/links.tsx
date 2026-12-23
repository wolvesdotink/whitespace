import { PillButton, TextField, type TextFieldProps, useTheme } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { Linking, View } from "react-native";

/** Links as the field for them holds them, one to a line. */
export const linesOf = (links: readonly string[] = []) => links.join("\n");

/** What such a field holds, for the hub. An address without a scheme gets `https://`. */
export const linksFrom = (lines: string): string[] =>
  lines
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line !== "")
    .map((line) => (/^[a-z][a-z0-9+.-]*:\/\//i.test(line) ? line : `https://${line}`));

/** The field for the links of a page. The hub alone checks them. */
export function LinksField({
  hint,
  ...field
}: Pick<TextFieldProps, "value" | "onChangeText" | "error" | "disabled" | "testID" | "ref"> & {
  /** Takes the place of the hint that says what belongs here. */
  hint?: string | undefined;
}) {
  const intl = useIntl();
  return (
    <TextField
      {...field}
      label={intl.formatMessage({ id: "links.label" })}
      hint={hint ?? intl.formatMessage({ id: "links.hint" })}
      multiline
      autoCapitalize="none"
      autoCorrect={false}
      spellCheck={false}
    />
  );
}

// The hub sends no other form, but an anchor to `javascript:` would run code
// in the app's origin, and one with a user name hides its host, so the app
// does not take the hub's word.
const LINK = /^https:\/\/([a-z0-9._-]+(?::\d+)?\/[\x21-\x7e]*)$/;

/**
 * The links of a page, each a button that opens it in the browser and shows
 * the whole address behind `https://`, so that it begins with its host and
 * hides nothing. The app fetches nothing from them.
 */
export function PageLinks({ links }: { links: readonly string[] }) {
  const theme = useTheme();
  const shown = links.flatMap((href) => {
    const address = LINK.exec(href)?.[1];
    return address === undefined ? [] : [{ href, label: address.replace(/^([^/]+)\/$/, "$1") }];
  });
  if (shown.length === 0) return null;
  return (
    <View
      style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}
      testID="page-links"
    >
      {shown.map(({ href, label }) => (
        <PillButton
          key={href}
          role="link"
          href={href}
          onPress={() => void Linking.openURL(href).catch(() => undefined)}
          label={label}
        />
      ))}
    </View>
  );
}
