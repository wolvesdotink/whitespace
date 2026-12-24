import type { IntlShape } from "react-intl";
import { managesPage } from "../members/api";
import { likersHref, publishedByHref } from "../people/routes";
import type { PostMenuProps } from "../profile/PostMenu";
import type { AccountApi } from "../session/controller";
import type { Role } from "./api";

/** Whether a member with `role` decides about what stands in the voice of the organisation. */
export const edits = (role: Role | null) => role !== null && role !== "member";

/** What the menu of `post`, in the voice of `organisation`, offers a member of it with `role`. */
export const voiceMenu = (
  api: AccountApi,
  intl: IntlShape,
  { organisation, role, post }: { organisation: string; role: Role; post: string },
): PostMenuProps => ({
  links: [
    {
      href: likersHref(post, organisation),
      label: intl.formatMessage({ id: edits(role) ? "likers.open" : "likers.howMany" }),
    },
    ...(managesPage({ role })
      ? [
          {
            href: publishedByHref("post", post, organisation),
            label: intl.formatMessage({ id: "publishedBy.title" }),
          },
        ]
      : []),
  ],
  ...(edits(role) && { onDelete: () => api.deletePost(post, organisation) }),
});
