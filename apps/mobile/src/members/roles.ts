import type { IntlShape } from "react-intl";

/** The words of a module's roles, in the person's language. */
export type RoleWords<R extends string> = {
  readonly name: (role: R, intl: IntlShape) => string;
  /** What the role allows, in a sentence. */
  readonly means: (role: R, intl: IntlShape) => string;
};

/**
 * What a person with one role may do to a member: the roles they may give
 * instead, and whether they may remove them.
 */
export type Offers<R extends string> = {
  readonly roles: readonly R[];
  readonly remove: boolean;
};
