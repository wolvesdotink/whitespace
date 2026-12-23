import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, TextField } from "@whitespace/ui";
import { type Href, useRouter } from "expo-router";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { isolate } from "../i18n/isolate";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import type { PageKind } from "../session/problems";
import { storesFor } from "../state/accountStores";
import type { Entry, PagesApi } from "./api";
import { LIST_PATHS } from "./routes";
import {
  ChangeNotice,
  DESCRIPTION_REFUSALS,
  NAME_REFUSALS,
  useChange,
  useRefusedField,
} from "./useChange";

/** 16 random bytes in hex, which name what a form makes. */
function newCreationKey(): string {
  const bytes = globalThis.crypto.getRandomValues(new Uint8Array(16));
  return [...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

/**
 * The form that makes an organisation or a project. It draws one creation
 * key, so that sending again after a lost answer makes no second one. The
 * hub then answers with what it stored and compares nothing, so the fields
 * stay locked until an answer says that nothing was made. The hub alone
 * checks the name and the description; its refusal shows under the field.
 */
export function CreateScreen({
  api,
  kind,
  words,
  requests,
  list,
  hrefOf,
}: {
  api: AccountApi;
  requests: Pick<PagesApi<string, unknown, Entry<string>>, "create">;
  kind: PageKind;
  words: Readonly<Record<"title" | "intro" | "create" | "lost", MessageId>>;
  /** The account's list, which `storesFor` owns: it reads again to hold the new one. */
  list: { readonly refresh: () => Promise<void> };
  hrefOf: (id: string) => Href;
}) {
  const intl = useIntl();
  const router = useRouter();
  const leave = useLeave(LIST_PATHS[kind]);
  const { announcer } = storesFor(api);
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
  const send = () =>
    change.run(
      () => requests.create({ name, description, creationKey }),
      (made) => {
        void list.refresh();
        announcer.say("newOrganisation.created", { name: isolate(made.name) });
        if (open.current) router.replace(hrefOf(made.id));
      },
    );
  return (
    <ActionScreen
      testID={`new-${kind}`}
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
              label={intl.formatMessage({ id: busy ? "newOrganisation.creating" : words.create })}
              onPress={() => void send()}
              disabled={busy}
            />
          )}
        </>
      }
    >
      <Panel gap="lg">
        <Text variant="title" level={1}>
          {intl.formatMessage({ id: words.title })}
        </Text>
        <Text tone="muted">{intl.formatMessage({ id: words.intro })}</Text>
        <TextField
          {...nameField}
          testID={`${kind}-name`}
          label={intl.formatMessage({ id: "newOrganisation.name" })}
          hint={intl.formatMessage({ id: "newOrganisation.nameHint" })}
          value={name}
          onChangeText={setName}
          autoComplete="off"
          disabled={busy || lost}
        />
        <TextField
          {...descriptionField}
          testID={`${kind}-description`}
          label={intl.formatMessage({ id: "newOrganisation.description" })}
          hint={intl.formatMessage({ id: "newOrganisation.descriptionHint" })}
          value={description}
          onChangeText={setDescription}
          multiline
          disabled={busy || lost}
        />
        {lost && <Text>{intl.formatMessage({ id: words.lost })}</Text>}
      </Panel>
    </ActionScreen>
  );
}
