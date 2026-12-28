import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { type Href, useRouter } from "expo-router";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { useFormGuard } from "../compose/UnloadGuard";
import { isolate } from "../i18n/isolate";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import type { PageKind } from "../session/problems";
import { storesFor } from "../state/accountStores";
import type { Entry, NameWords, PagesApi } from "./api";
import { LIST_PATHS } from "./routes";
import { ChangeNotice, useChange } from "./useChange";
import { WordsFields } from "./WordsFields";

/** 16 random bytes in hex, which name what a form makes. */
export function newCreationKey(): string {
  const bytes = globalThis.crypto.getRandomValues(new Uint8Array(16));
  return [...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

/**
 * The form that makes an organisation or a project. It draws one creation
 * key, so that sending again after a lost answer makes no second one. The
 * hub then answers with what it stored and compares nothing, so the fields
 * stay locked until an answer says that nothing was made.
 */
export function CreateScreen({
  api,
  kind,
  words,
  requests,
  list,
  hrefOf,
  owner = "",
  back = LIST_PATHS[kind],
}: {
  api: AccountApi;
  requests: Pick<PagesApi<string, unknown, Entry<string>>, "create">;
  kind: PageKind;
  words: Readonly<Record<"title" | "intro" | "create" | "lost", MessageId>>;
  /** The list of the owner to be, which `storesFor` owns: it reads again to hold the new one. */
  list: { readonly refresh: () => Promise<void> };
  hrefOf: (id: string) => Href;
  /** The name that `intro` takes, for one that an organisation is to own. */
  owner?: string;
  back?: Href & string;
}) {
  const intl = useIntl();
  const router = useRouter();
  const leave = useLeave(back);
  const { announcer } = storesFor(api);
  const [creationKey] = useState(newCreationKey);
  const [typed, setTyped] = useState<NameWords>({ name: "", description: "" });
  const letGo = useFormGuard(typed.name !== "" || typed.description !== "");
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
  const { busy, failed } = change;
  const lost = failed !== null && failed.again !== null;
  const send = () =>
    change.run(
      () => requests.create({ ...typed, creationKey }),
      (made) => {
        void list.refresh();
        announcer.say("newOrganisation.created", { name: isolate(made.name) });
        letGo();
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
        <Text tone="muted">
          {intl.formatMessage({ id: words.intro }, { owner: isolate(owner) })}
        </Text>
        <WordsFields kind={kind} words={typed} setWords={setTyped} change={change} locked={lost} />
        {lost && <Text>{intl.formatMessage({ id: words.lost })}</Text>}
      </Panel>
    </ActionScreen>
  );
}
