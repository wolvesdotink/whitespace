import { useState } from "react";
import { useIntl } from "react-intl";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { type Leaving, MembershipsScreen, type Subject } from "../members/MembershipsScreen";
import { ORGANISATIONS_PATH } from "../organisations/routes";
import type { AccountApi } from "../session/controller";
import { PagedList } from "../state/pagedList";
import type { ProjectEntry } from "./api";
import { ROLE_WORDS } from "./roles";
import { projectHref } from "./routes";

const WORDS = {
  title: "projects.voice.title",
  loading: "projects.voice.loading",
  empty: "projects.voice.empty",
  rule: "organisations.rule",
  more: "projects.more",
  loadingMore: "projects.loadingMore",
  open: "projects.open",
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

/**
 * The projects `organisation` is a member of, and the invitations to others,
 * for its owners and admins, who open each in its name.
 */
export function OrganisationProjects({
  api,
  organisation,
}: {
  api: AccountApi;
  organisation: string;
}) {
  const intl = useIntl();
  const [requests] = useState(() => api.projectsOf(organisation));
  const [list] = useState(() => new PagedList<ProjectEntry>(requests.list));
  return (
    <MembershipsScreen
      api={api}
      requests={requests}
      list={list}
      testID="organisation-projects"
      words={WORDS}
      about={ABOUT}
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
    />
  );
}
