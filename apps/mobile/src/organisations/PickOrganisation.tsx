import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { Keyboard, View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { type Change, HANDLE_REFUSALS, useEntered, useRefusedField } from "../members/useChange";
import { BylineView } from "../page/Timeline";
import type { AccountApi } from "../session/controller";
import { pictureOf } from "../state/pictures";
import { type SearchText, searchFor } from "../state/useFoundList";
import type { FoundOrganisation } from "./api";
import { FoundList } from "./FoundOrganisations";

/**
 * Finds an organisation by its name, for the form that `change` sends, and
 * says which one is chosen. Organisations have no handle, so the website
 * tells two of one name apart. A new search takes the choice back, or the
 * form would send one that the results do not show.
 */
export function PickOrganisation({
  api,
  change,
  chosen,
  choose,
}: {
  api: AccountApi;
  change: Change;
  chosen: FoundOrganisation | null;
  choose: (found: FoundOrganisation | null) => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [name, setName] = useEntered(change, "");
  const [wrong, setWrong] = useState<MessageId | null>(null);
  const [search, setSearch] = useState<SearchText | null>(null);
  const { ref, ...field } = useRefusedField(change, HANDLE_REFUSALS);
  const find = () => {
    const { query, wrong = null } = searchFor(name);
    setWrong(wrong);
    choose(null);
    setSearch(wrong === null ? { query } : null);
    if (wrong === null) Keyboard.dismiss();
  };
  return (
    <View style={{ gap: theme.space.md }}>
      <TextField
        {...field}
        {...(wrong !== null && { error: intl.formatMessage({ id: wrong }) })}
        ref={ref}
        testID="invite-organisation"
        label={intl.formatMessage({ id: "projects.invite.name" })}
        hint={intl.formatMessage({ id: "projects.invite.hint" })}
        value={name}
        onChangeText={(text) => {
          setWrong(null);
          setName(text);
        }}
        autoCorrect={false}
        spellCheck={false}
        returnKeyType="search"
        onSubmitEditing={find}
        disabled={change.busy}
      />
      <View style={{ flexDirection: "row" }}>
        <PillButton
          label={intl.formatMessage({ id: "search.go" })}
          onPress={find}
          disabled={change.busy}
        />
      </View>
      {chosen !== null ? (
        <Chosen {...chosen} />
      ) : (
        search !== null && (
          <FoundList api={api} search={search}>
            {(found) => (
              <View key={found.id} style={{ gap: theme.space.sm }}>
                <BylineView
                  byline={{
                    // The space keeps the name apart from the website where both are read as one text.
                    name: `${found.name} `,
                    ...pictureOf(found.id, found.picture),
                    handle: found.website,
                  }}
                />
                <View style={{ flexDirection: "row" }}>
                  <PillButton
                    label={intl.formatMessage({ id: NAMED_LABELS.chooseOrganisation.label })}
                    name={intl.formatMessage(
                      { id: NAMED_LABELS.chooseOrganisation.name },
                      { name: isolate(found.name), website: isolate(found.website) },
                    )}
                    onPress={() => choose(found)}
                    disabled={change.busy}
                  />
                </View>
              </View>
            )}
          </FoundList>
        )
      )}
    </View>
  );
}

/** Which one is chosen and who answers for it. It takes focus: the results with the pressed button are gone. */
function Chosen({ name, website }: FoundOrganisation) {
  const intl = useIntl();
  const sentence = useRef<FocusTarget>(null);
  useEffect(() => focus(sentence.current), []);
  return (
    <View ref={sentence} tabIndex={-1} testID="invite-chosen">
      <Text>
        {intl.formatMessage(
          { id: "projects.invite.chosen" },
          { name: isolate(name), website: isolate(website) },
        )}{" "}
        {intl.formatMessage({ id: "projects.invite.answers" })}
      </Text>
    </View>
  );
}
