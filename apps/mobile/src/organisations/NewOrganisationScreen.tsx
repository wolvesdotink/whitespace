import { Panel, PillButton, Text, TextField } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { isolate } from "../i18n/isolate";
import { useLeave } from "../people/useLeave";
import { checkBio, checkName } from "../profile/rules";
import type { AccountApi } from "../session/controller";
import type { OrganisationRefusal } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { organisationHref } from "./routes";
import {
  ChangeNotice,
  DESCRIPTION_REFUSALS,
  NAME_REFUSALS,
  useChange,
  useRefusedField,
} from "./useChange";

/** 16 random bytes in hex, which name the organisation a form makes. */
function newCreationKey(): string {
  const bytes = globalThis.crypto.getRandomValues(new Uint8Array(16));
  return [...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** The first rule the form breaks: the hub's, which are those of a profile's name and bio. */
function brokenRule(name: string, description: string): OrganisationRefusal | null {
  switch (checkName(name)) {
    case null:
      break;
    case "too_short":
      return "name_too_short";
    default:
      return "name_too_long";
  }
  switch (checkBio(description)) {
    case null:
      return null;
    case "too_long":
      return "description_too_long";
    default:
      return "too_many_line_breaks";
  }
}

/**
 * The form that makes an organisation. It draws one creation key, so that
 * sending again after a lost answer makes no second one. The hub then
 * answers with what it stored and compares nothing, so the fields stay
 * locked until an answer says that nothing was made.
 */
export function NewOrganisationScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const router = useRouter();
  const leave = useLeave();
  const { organisations, announcer } = storesFor(api);
  const [creationKey] = useState(newCreationKey);
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  // The answer can arrive after the person went back, or after another
  // account took this one's place. Then it opens nothing.
  const open = useRef(false);
  useEffect(() => {
    open.current = true;
    return () => {
      open.current = false;
    };
  }, []);
  const change = useChange(() => {});
  const nameField = useRefusedField(change, NAME_REFUSALS);
  const descriptionField = useRefusedField(change, DESCRIPTION_REFUSALS);
  const { busy, failed } = change;
  const lost = failed !== null && failed.again !== null;
  const create = () =>
    change.run(
      async () => {
        const code = brokenRule(name, description);
        return code === null
          ? api.createOrganisation({ name, description, creationKey })
          : { ok: false, problem: { kind: "organisation", code } };
      },
      (made) => {
        void organisations.refresh();
        announcer.say("newOrganisation.created", { name: isolate(made.name) });
        if (open.current) router.replace(organisationHref(made.id));
      },
    );
  return (
    <ActionScreen
      testID="new-organisation"
      actions={
        <>
          <ChangeNotice change={change} />
          <PillButton
            label={intl.formatMessage({ id: "common.cancel" })}
            onPress={leave}
            disabled={busy}
          />
          {!lost && (
            <PillButton
              variant="primary"
              label={intl.formatMessage({
                id: busy ? "newOrganisation.creating" : "newOrganisation.create",
              })}
              onPress={() => void create()}
              disabled={busy}
            />
          )}
        </>
      }
    >
      <Panel gap="lg">
        <Text variant="title" level={1}>
          {intl.formatMessage({ id: "newOrganisation.title" })}
        </Text>
        <Text tone="muted">{intl.formatMessage({ id: "newOrganisation.intro" })}</Text>
        <TextField
          {...nameField}
          testID="organisation-name"
          label={intl.formatMessage({ id: "newOrganisation.name" })}
          hint={intl.formatMessage({ id: "newOrganisation.nameHint" })}
          value={name}
          onChangeText={setName}
          autoComplete="off"
          disabled={busy || lost}
        />
        <TextField
          {...descriptionField}
          testID="organisation-description"
          label={intl.formatMessage({ id: "newOrganisation.description" })}
          hint={intl.formatMessage({ id: "newOrganisation.descriptionHint" })}
          value={description}
          onChangeText={setDescription}
          multiline
          disabled={busy || lost}
        />
        {lost && <Text>{intl.formatMessage({ id: "newOrganisation.lost" })}</Text>}
      </Panel>
    </ActionScreen>
  );
}
