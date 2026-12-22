import { Panel, PillButton, Text } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { ProfileForm } from "../profile/ProfileForm";
import type { AccountApi, OwnProfile } from "../session/controller";
import type { Problem } from "../session/problems";
import { useAccountApi } from "../session/SessionProvider";

/** Edits the display name, the handle and the bio of the signed-in account. */
export default function EditProfileScreen() {
  const api = useAccountApi();
  if (api === null) return null;
  return <EditProfile key={api.account} api={api} />;
}

/** The screen for `api`. Exported for the tests. */
export function EditProfile({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const router = useRouter();
  const [loaded, setLoaded] = useState<
    | { kind: "loading" }
    | { kind: "ready"; profile: OwnProfile | null }
    | { kind: "error"; problem: Problem }
  >({ kind: "loading" });
  const [attempt, setAttempt] = useState(0);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` starts a new read.
  useEffect(() => {
    let live = true;
    api.readProfile().then(
      (read) => {
        if (!live) return;
        setLoaded(
          read.ok
            ? { kind: "ready", profile: read.value }
            : { kind: "error", problem: read.problem },
        );
      },
      () => {
        if (live) setLoaded({ kind: "error", problem: { kind: "unexpected" } });
      },
    );
    return () => {
      live = false;
    };
  }, [api, attempt]);

  const leave = () => {
    if (router.canGoBack()) router.back();
    else router.replace("/profile");
  };
  const cancel = { label: intl.formatMessage({ id: "common.cancel" }), onPress: leave };

  if (loaded.kind !== "ready") {
    // The form starts from the current profile and sends all its fields. Cancel
    // stays in the action bar, where the form has it, also after a failed read.
    return (
      <ActionScreen testID="edit-profile" actions={<PillButton {...cancel} />}>
        <Panel gap="lg">
          <Text variant="title" role="heading">
            {intl.formatMessage({ id: "editProfile.title" })}
          </Text>
          {loaded.kind === "loading" ? (
            <Text tone="muted" aria-live="polite">
              {intl.formatMessage({ id: "ownProfile.loading" })}
            </Text>
          ) : (
            <ProblemNotice
              problem={loaded.problem}
              action={{
                label: intl.formatMessage({ id: "common.tryAgain" }),
                onPress: () => {
                  setLoaded({ kind: "loading" });
                  setAttempt((n) => n + 1);
                },
              }}
            />
          )}
        </Panel>
      </ActionScreen>
    );
  }

  return (
    <ProfileForm
      testID="edit-profile"
      api={api}
      initial={loaded.profile}
      withBio
      title={intl.formatMessage({ id: "editProfile.title" })}
      submitLabel={intl.formatMessage({ id: "editProfile.save" })}
      secondary={cancel}
      onSaved={leave}
    />
  );
}
