import { PillButton } from "@whitespace/ui";
import { useCallback, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { managesPage } from "../members/api";
import { type Leaving, MembershipsScreen, type Subject } from "../members/MembershipsScreen";
import { projectSharesHref } from "../money/routes";
import { useLinkTo } from "../navigation/useLinkTo";
import type { Organisation } from "../organisations/api";
import { ORGANISATIONS_PATH } from "../organisations/routes";
import { useLeave } from "../people/useLeave";
import { Opening } from "../places/Opening";
import type { AccountApi, Outcome } from "../session/controller";
import { storesFor } from "../state/accountStores";
import type { ProjectEntry } from "./api";
import { ManagersOnly } from "./ManagersOnly";
import { ROLE_WORDS } from "./roles";
import { newProjectHref, projectHref } from "./routes";

const WORDS = {
  title: "projects.voice.title",
  loading: "projects.voice.loading",
  empty: "projects.voice.empty",
  rule: "organisations.rule",
  more: "projects.more",
  loadingMore: "projects.loadingMore",
  open: "projects.open",
  create: "newProject.title",
} as const;

const ABOUT: Subject = {
  memberships: "projects.voice.memberships",
  joined: "projects.voice.joined",
  declined: "projects.voice.declined",
  invitedPublic: "projects.voice.invitedPublic",
  invitedWithPart: "projects.voice.invitedWithPart",
};

const LEAVING: Leaving<ProjectEntry> = {
  question: ({ role, archived }) =>
    archived
      ? "projects.voice.leaveArchivedConfirm"
      : role === "owner"
        ? null
        : "projects.voice.leaveConfirm",
  stays: "projects.voice.ownerStays",
  left: "projects.voice.left",
  button: NAMED_LABELS.leaveProject,
};

/** The organisation, and whether the hub takes support for it and lets the account divide it. */
type Opened = Organisation & { readonly takesMoney: boolean };

/**
 * The projects `organisation` is a member of, and the invitations to others,
 * for its owners and admins, who open each in its name and make new ones that
 * it owns. Its owners get to the shares of a project's money, which are theirs
 * alone to divide.
 */
export function OrganisationProjects({
  api,
  organisation,
}: {
  api: AccountApi;
  organisation: string;
}) {
  const leave = useLeave(ORGANISATIONS_PATH);
  // Together, so that nothing moves once the list shows. The hub answers the
  // second to the owners alone, and says whether it takes support.
  const read = useCallback(async (): Promise<Outcome<Opened>> => {
    const [page, money] = await Promise.all([
      api.organisations.read(organisation),
      api.money.receivingOf(organisation).readReceiving(),
    ]);
    if (!page.ok) return page;
    const takesMoney = money.ok && money.value.state !== "closed" && !money.value.onlyPays;
    return { ok: true, value: { ...page.value, takesMoney } };
  }, [api, organisation]);
  return (
    <Opening testID="organisation-projects" back={leave} read={read} loading={WORDS.loading}>
      {(page) =>
        managesPage(page) ? (
          <Projects api={api} organisation={page} />
        ) : (
          <ManagersOnly testID="organisation-projects" name={page.name} back={leave} />
        )
      }
    </Opening>
  );
}

function Projects({
  api,
  organisation: { id: organisation, name: called, takesMoney },
}: {
  api: AccountApi;
  organisation: Opened;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const [requests] = useState(() => api.projectsOf(organisation));
  const { projects } = storesFor(api);
  const { label, name } = NAMED_LABELS.moneyOfProject;
  return (
    <MembershipsScreen
      api={api}
      requests={requests}
      list={projects.of(organisation)}
      testID="organisation-projects"
      words={WORDS}
      about={ABOUT}
      invitedFor={intl.formatMessage(
        { id: "projects.voice.invitedFor" },
        { organisation: isolate(called) },
      )}
      createHref={newProjectHref(organisation)}
      roles={ROLE_WORDS}
      standing={({ role, archived }) =>
        intl.formatMessage(
          { id: archived ? "projects.voice.roleArchived" : "projects.voice.role" },
          { role: ROLE_WORDS.name(role, intl) },
        )
      }
      back={ORGANISATIONS_PATH}
      hrefOf={(id) => projectHref(id, organisation)}
      leaving={LEAVING}
      onLeft={({ id }) => projects.member(id, organisation, null)}
      more={(entry) =>
        takesMoney && (
          <View style={{ flexDirection: "row" }}>
            <PillButton
              label={intl.formatMessage({ id: label })}
              name={intl.formatMessage({ id: name }, { name: isolate(entry.name) })}
              {...linkTo(projectSharesHref(entry.id, organisation))}
            />
          </View>
        )
      }
    />
  );
}
