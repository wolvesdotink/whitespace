import { graphemes } from "@whitespace/ui";
import type { IntlShape } from "react-intl";
import { GROUP_NAME_MAX } from "../compose/rules";
import { isolate } from "../i18n/isolate";
import { nameOf } from "../people/PeopleList";
import type { PublicProfile } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import type { Chat, GroupFailure, MessagesSnapshot } from "./store";

/** How many people name a group that has no name. */
const NAMED = 3;

/** What an account is called inside a sentence. */
export type NameOf = (account: string) => string;

type People = MessagesSnapshot["people"];

/** A name as a reader tells it from another: case, width and space make no difference. */
const lookOf = (name: string) => name.normalize("NFKC").toLowerCase().replace(/\s+/gu, " ").trim();

/**
 * What the accounts of `people` are called. In a group, `there` are the accounts
 * in it, with this one: whoever has no name, the name of somebody else there or
 * a name with an `@` stands with the handle, which no two accounts share.
 */
export function namesIn(people: People, intl: IntlShape, there?: readonly string[]): NameOf {
  const calledOf = (account: string) => nameOf(people.get(account) ?? { kind: "unknown" }, intl);
  const looks = new Map([...new Set(there)].map((one) => [one, lookOf(calledOf(one))]));
  return (account) => {
    const byline = people.get(account);
    const name = calledOf(account);
    if (there === undefined || byline?.kind !== "profile") return isolate(name);
    const { display_name, handle } = byline.profile;
    const look = lookOf(name);
    const shared = [...looks].some(([other, its]) => other !== account && its === look);
    if (display_name.trim() !== "" && !shared && !look.includes("@")) return isolate(name);
    return intl.formatMessage(
      { id: "messages.group.nameAndHandle" },
      { name: isolate(name), handle: isolate(handle) },
    );
  };
}

/** What `profile` is called next to the people `there`, before they are in the group. */
export function calledNextTo(
  profile: PublicProfile,
  people: People,
  intl: IntlShape,
  there: readonly string[],
): string {
  const { account } = profile;
  const all = new Map(people).set(account, { kind: "profile", profile });
  return namesIn(all, intl, [...there, account])(account);
}

/** The names, for the inside of a sentence. */
export function listed(accounts: readonly string[], nameOf: NameOf): string {
  return accounts.map(nameOf).join(", ");
}

/** As much of a group's name as the app lets through. A changed client can send a longer one. */
export function shownName(name: string): string {
  const all = graphemes(name);
  return all.length > GROUP_NAME_MAX ? `${all.slice(0, GROUP_NAME_MAX).join("")}…` : name;
}

/** What a group is called: its name, or who is in it while it has none. */
export function groupTitle(
  group: NonNullable<Chat["group"]>,
  members: readonly string[],
  nameOf: NameOf,
  intl: IntlShape,
): string {
  if (group.name !== null) return shownName(group.name);
  const names = listed(members.slice(0, NAMED), nameOf);
  const [none, some, more] =
    group.thread === undefined
      ? (["messages.group.unnamed", "messages.group.with", "messages.group.withMore"] as const)
      : ([
          "messages.group.threadAlone",
          "messages.group.thread",
          "messages.group.threadMore",
        ] as const);
  const id = members.length === 0 ? none : members.length > NAMED ? more : some;
  return intl.formatMessage({ id }, { names });
}

/** Whether the title of a group names everybody in it already. */
export function titleNamesAll(
  group: NonNullable<Chat["group"]>,
  members: readonly string[],
): boolean {
  return group.name === null && members.length <= NAMED;
}

/**
 * The sentence for a problem that is not one of the group. The hub's limits here
 * count per account, so the general sentence about a device or its network
 * would mislead.
 */
function problemText(problem: Problem, intl: IntlShape): string {
  if (problem.kind === "rate_limited" && problem.retryAt !== undefined)
    return intl.formatMessage(
      { id: "messages.group.error.often" },
      { until: problem.retryAt * 1000 },
    );
  const { id, values } = messageOf(problem);
  return intl.formatMessage({ id }, values);
}

/** Why a group was not started. */
export function whyNotStarted(
  { failed, accounts }: GroupFailure,
  nameOf: NameOf,
  intl: IntlShape,
): string {
  switch (failed) {
    case "not_reachable":
      return accounts.length > 0
        ? intl.formatMessage(
            { id: "messages.group.error.notReachable" },
            { names: listed(accounts, nameOf) },
          )
        : intl.formatMessage({ id: "messages.group.error.notTogether" });
    case "came_back":
      return whyNotChanged({ failed }, listed(accounts, nameOf), intl);
    case "group_full":
      return intl.formatMessage({ id: "messages.group.error.full" });
    case "too_many_added":
      return intl.formatMessage({ id: "messages.group.error.tooMany" });
    case "name":
      return intl.formatMessage({ id: "messages.group.error.name" });
    default:
      return whyNotChanged({ failed }, "", intl);
  }
}

/** Why a group did not take somebody in or let them go. `name` is what they are called. */
export function whyNotChanged(
  { failed }: Pick<GroupFailure, "failed">,
  name: string,
  intl: IntlShape,
): string {
  switch (failed) {
    case "not_reachable":
      return intl.formatMessage({ id: "messages.group.error.notInvited" }, { name });
    case "came_back":
      return intl.formatMessage({ id: "messages.cameBack.sayFirst" }, { names: name });
    case "group_full":
      return intl.formatMessage({ id: "messages.group.error.noRoom" }, { name });
    case "account_left":
      return intl.formatMessage({ id: "messages.group.error.left" }, { name });
    case "no_device":
      return intl.formatMessage({ id: "messages.group.error.noDevice" }, { name });
    case "thread_exists":
      return intl.formatMessage({ id: "collaborations.thread.waits" });
    case "thread_closed":
      return intl.formatMessage({ id: "collaborations.thread.closed" });
    case "busy":
      return intl.formatMessage({ id: "messages.group.error.busy" });
    case "waiting":
      return intl.formatMessage({ id: "messages.group.error.waiting" });
    case "name":
      return intl.formatMessage({ id: "messages.group.error.name" });
    case "already_replaced":
      return intl.formatMessage({ id: "messages.goesOnElsewhere" });
    // One person has ten devices at most, and the page of a group that is over says so.
    case "too_many_added":
    case "over":
      return intl.formatMessage({ id: "problem.unexpected" });
    default:
      return problemText(failed, intl);
  }
}
