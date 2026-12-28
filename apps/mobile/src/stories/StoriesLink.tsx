import { PillButton } from "@whitespace/ui";
import type { Href } from "expo-router";
import { useCallback } from "react";
import { useIntl } from "react-intl";
import { useLinkTo } from "../navigation/useLinkTo";
import type { Role } from "../organisations/api";
import { projectStoriesHref, storiesHref } from "../people/routes";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { projectStoryKey } from "../state/storyDraft";
import { readStoriesInProject, useHasStories } from "./useStories";

/**
 * The way to an account's stories in a page header: shown only while the
 * account has a live story that verified. It carries no number and no
 * other mark. `role` is the account's in the organisation whose stories they are.
 */
export function StoriesLink({
  api,
  account,
  role = null,
}: {
  api: AccountApi;
  account: string;
  role?: Role | null;
}) {
  const read = useCallback(
    (signal: AbortSignal) => api.readStories(account, signal),
    [api, account],
  );
  const again = useCallback(() => account === api.account, [api, account]);
  const has = useHasStories(api, read, again);
  return has && <OpenStories href={storiesHref(account, role)} />;
}

/** The same for a project. A `member` is also led to those that only members read. */
export function ProjectStoriesLink({
  api,
  project,
  member,
}: {
  api: AccountApi;
  project: string;
  member: boolean;
}) {
  const has = useProjectHasStories(api, project, member);
  return has && <OpenStories href={projectStoriesHref(project)} />;
}

/**
 * Whether the project has a live story that verified, for a `member`, or who
 * acts there for `organisation`, also one that only members read.
 */
export function useProjectHasStories(
  api: AccountApi,
  project: string,
  member: boolean,
  organisation: string | null = null,
): boolean {
  const read = useCallback(
    (signal: AbortSignal) => readStoriesInProject(api, project, member, signal),
    [api, project, member],
  );
  // Once the person opened the writer for the project, they may have published there.
  const again = useCallback(
    () => storesFor(api).projectStories.has(projectStoryKey(project, organisation)),
    [api, project, organisation],
  );
  return useHasStories(api, read, again, storesFor(api).blockStore);
}

export function OpenStories({ href }: { href: Href }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <PillButton
      {...linkTo(href)}
      label={intl.formatMessage({ id: "stories.open" })}
      testID="stories-link"
    />
  );
}
