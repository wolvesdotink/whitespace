import { Panel, PillButton, Text, TextField } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { useTabBarScroll } from "../navigation/useTabBarScroll";
import { useTabBarSpace } from "../navigation/useTabBarSpace";
import { checkHandle } from "../profile/rules";
import { messageOf } from "../session/problems";
import { handleOf } from "./resolvePage";
import { pageHref } from "./routes";

/**
 * Opens an account's page by its handle: the one way to find someone while
 * there is no search. No list of accounts and no suggestions. The handle
 * rules are checked at the field; whether anyone has the handle, the page
 * says. Nothing typed here is kept. "Open page" is the field's submit, a
 * button and no link, so every way to open the page runs the check.
 */
export function FindByHandle() {
  const intl = useIntl();
  const router = useRouter();
  const tabBar = useTabBarSpace();
  const scroll = useTabBarScroll();
  const [value, setValue] = useState("");
  const [tried, setTried] = useState(false);
  const handle = handleOf(value);
  const code = checkHandle(handle);
  const error =
    tried && code !== null
      ? intl.formatMessage(messageOf({ kind: "field", field: "handle", code }))
      : undefined;
  const open = () => {
    setTried(true);
    if (code === null) router.push(pageHref(handle));
  };
  return (
    <ActionScreen
      testID="find-by-handle"
      endSpace={tabBar}
      scroll={scroll}
      actions={
        <PillButton
          variant="primary"
          label={intl.formatMessage({ id: "find.open" })}
          onPress={open}
        />
      }
    >
      <Panel gap="lg">
        <Text variant="title" role="heading">
          {intl.formatMessage({ id: "find.title" })}
        </Text>
        <Text>{intl.formatMessage({ id: "find.body" })}</Text>
        <TextField
          testID="find-handle"
          label={intl.formatMessage({ id: "find.label" })}
          hint={intl.formatMessage({ id: "find.hint" })}
          value={value}
          onChangeText={(text) => {
            setValue(text);
            setTried(false);
          }}
          autoCapitalize="none"
          autoCorrect={false}
          spellCheck={false}
          returnKeyType="go"
          onSubmitEditing={open}
          {...(error !== undefined && { error })}
        />
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "find.noSearch" })}
        </Text>
      </Panel>
    </ActionScreen>
  );
}
