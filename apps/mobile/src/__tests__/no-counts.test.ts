// Likes, follower counts and view counts are visible only to the account
// they belong to (docs/PLAN.md, "Likes, counts and comments"). The feed and
// the design system show content to everyone else, so none of their types
// may carry a count. If a prop or field like `likeCount` existed, someone
// would soon render it. This test makes adding one a deliberate decision.
//
// It reads every name a component or type could carry a count under: the
// properties of types, interfaces and inline object types, the names in
// destructured parameters, the attributes passed in JSX, and the keys of
// object literals, which an inferred type or a spread can turn into props. It splits
// camelCase names into words and fails on a word that names a count or an
// engagement signal. It checks names, not meaning: a count under an
// innocent name passes, so review still matters.
//
// It reads every source file of the app but the hubs that its tests talk to,
// and the design system's components. Follow words count too: `followedBy`,
// `follows` and `following` are flagged like `followers`.
//
// The own profile shows the owner their numbers. Those names pass only
// through OWNER_ONLY below, one file and one name at a time, each with its
// reason, as the hub marks its own with `internal count:`. The same name in
// any other file still fails, so a public page cannot take the owner's
// numbers over without a new entry that a reviewer sees.
//
// A page can also pass the numbers on without naming a field, as in
// `<Card {...own.value} />`. So the names that hand them out (the type
// `OwnNumbers`, the call `readOwnNumbers` and the hook `useOwnProfile`) are
// owner-only slots too: any mention of them, as a type, an import, a call
// or a declaration, needs an OWNER_ONLY entry for its file. The owner's
// lists of followers and followed accounts are the owner's only as well, so
// `readPeople` and `removeFollower`, which read and change them, are slots
// of the same kind.
//
// Likes follow the same rule. The liker's own like of a post is a yes or no
// answered only to the liker, so the names that read and change it
// (`readLikes`, `setLike`, the hub's `likes` and `liked`, the store's
// `likes`) pass only in the files that list them. How many accounts like a
// post or a story, and who, is the author's alone, and how many the members'
// of the organisation in whose voice a post or a story is: `readLikers` and
// `readStoryLikers` are owner-only slots, and `total` passes only where they
// read it.
//
// How often a post or a story was viewed is its author's alone too, and for
// one in the voice of an organisation its editors' and above:
// `readOwnViews` and the component that shows its answer, `OwnViews`, are
// owner-only slots.
//
// The cost page is the one screen that shows a number of accounts, and it
// is no account's count: the hub publishes the accounts it held when it
// closed each month, a platform total that names nobody (costs module
// README, "The platform's costs"). The names that carry it, and the hub's
// `total_cost_minor`, pass only in the files of PLATFORM_TOTALS, each with
// its reason; any other file that names them fails, so no other screen can
// pick the number up unseen.
//
// The band of followers of a person who joined the directory of people open to
// work together is the one thing the app shows about somebody else's
// followers (docs/decisions/0011-collaborations.md, section 10). Its words,
// `BAND_NAMES`, pass only in the files of DIRECTORY_BANDS.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import ts from "typescript";

const COUNT_WORDS = new Set([
  "count",
  "counts",
  "total",
  "like",
  "likes",
  "liked",
  "likers",
  "follower",
  "followers",
  "followed",
  "follows",
  "following",
  "view",
  "views",
  "viewer",
  "viewers",
  "play",
  "plays",
  "impression",
  "impressions",
  "reach",
  "engagement",
  "popularity",
  "score",
  "trending",
  "reactions",
  "shares",
  "reposts",
]);

/** Splits `likeCount` or `view_count` into lower-case words. */
function wordsOf(name: string): string[] {
  return name
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .split(/[\s_-]+/)
    .map((word) => word.toLowerCase())
    .filter((word) => word !== "");
}

/**
 * A name and where it is. `slotOnly` marks a plain identifier, which is
 * checked against the owner-only slots but not against the count words:
 * a type such as `ViewerState` is not a count.
 */
type Found = { name: string; where: string; slotOnly?: boolean };

/** Every name in a source that could carry a count, with its line. */
function namesIn(path: string, text: string): Found[] {
  const source = ts.createSourceFile(path, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const found: Found[] = [];
  const add = (name: ts.Node) => {
    const { line } = source.getLineAndCharacterOfPosition(name.getStart(source));
    // A computed key in a string, `{ ["likeCount"]: 3 }`, names a property too.
    const key =
      ts.isComputedPropertyName(name) && ts.isStringLiteralLike(name.expression)
        ? name.expression.text
        : name.getText(source);
    found.push({ name: key.replace(/["'`]/g, ""), where: `${path}:${line + 1}` });
  };
  const visit = (node: ts.Node) => {
    // Fields of types, interfaces, inline object types and classes.
    if (ts.isPropertySignature(node) || ts.isPropertyDeclaration(node)) add(node.name);
    // `{ likeCount }` or `{ likes: count }` in a parameter or a variable.
    if (ts.isBindingElement(node)) {
      add(node.propertyName ?? node.name);
      if (node.propertyName !== undefined && ts.isIdentifier(node.name)) add(node.name);
    }
    // `<Card likeCount={n} />`
    if (ts.isJsxAttribute(node)) add(node.name);
    // `{ likeCount: 3 }` and `{ likes }` in an object literal. `typeof` can
    // make a props type of one, and a JSX spread passes it on.
    if (ts.isPropertyAssignment(node) || ts.isShorthandPropertyAssignment(node)) add(node.name);
    // Methods, getters and setters, in an object literal, a class or a type.
    // A spread reads `{ get likeCount() { return 3; } }` like a plain field.
    if (
      ts.isMethodDeclaration(node) ||
      ts.isMethodSignature(node) ||
      ts.isGetAccessorDeclaration(node) ||
      ts.isSetAccessorDeclaration(node)
    )
      add(node.name);
    // `stats.likeCount` reads one. A page that shows a field of the hub's
    // counts has to name it.
    if (ts.isPropertyAccessExpression(node)) add(node.name);
    // `answer["follower_count"]` or `answer[`views`]` reads one, and
    // `props["likeCount"] = 3` adds one.
    if (ts.isElementAccessExpression(node) && ts.isStringLiteralLike(node.argumentExpression))
      add(node.argumentExpression);
    // Every identifier, for the owner-only slots: `OwnNumbers` as a type,
    // `useOwnProfile` as a call or an import.
    if (ts.isIdentifier(node)) {
      const { line } = source.getLineAndCharacterOfPosition(node.getStart(source));
      found.push({ name: node.text, where: `${path}:${line + 1}`, slotOnly: true });
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
  return found;
}

// Names that platforms and libraries define, which split into a count word
// by accident: SVG's `viewBox`, React Native's `Animated.View`, and the
// client core's viewer state, which is the device that verifies posts, not
// a count of who saw them. `viewer` is the option that passes that state to
// `readPostComments`. `sharesFigures`, `shares_figures` to the hub, says yes or no: whether the terms of a
// collaboration have a side share its figures. It holds no figure.
// `minimumViewTime` and `viewAreaCoveragePercentThreshold` are what a
// `FlatList` calls the time and the share of the screen after which a row
// counts as on screen.
const PLATFORM_NAMES = new Set([
  "viewBox",
  "View",
  "minimumViewTime",
  "viewAreaCoveragePercentThreshold",
  "viewer",
  "createViewerState",
  "deleteViewerState",
  "loadViewerState",
  "saveViewerState",
  "sharesFigures",
  "shares_figures",
]);

// Names that hold content only the owner may see, whatever they are called.
// They are flagged like a count, so each use needs an OWNER_ONLY entry.
const OWNER_SLOTS = new Set([
  "ownerOnly",
  "OwnNumbers",
  "readOwnNumbers",
  "useOwnProfile",
  "readPeople",
  "readBlocks",
  "removeFollower",
  "readLikers",
  "readStoryLikers",
  "readOwnViews",
  "OwnViews",
  "readUsage",
  "stored_byte_seconds",
  "storedByteSeconds",
  "served_bytes",
  "servedBytes",
]);

/**
 * Names that carry what only the owner may see, by file: their numbers and
 * their lists. Each entry needs a reason: these may only reach the account
 * they belong to.
 */
const OWNER_ONLY: readonly { file: string; name: string; reason: string }[] = [
  {
    file: "apps/mobile/src/collaborations/FiguresOfPart.tsx",
    name: "likes",
    reason: "The likes of a part that were shared with the other side, for the two sides.",
  },
  {
    file: "apps/mobile/src/collaborations/FiguresOfPart.tsx",
    name: "views",
    reason: "The views of a part that were shared with the other side, for the two sides.",
  },
  {
    file: "apps/mobile/src/collaborations/PartnershipPage.tsx",
    name: "count",
    reason: "How many posts and stories were published for a paid month, for the two sides.",
  },
  {
    file: "apps/mobile/src/collaborations/api.ts",
    name: "followers",
    reason: "Whether the sender attaches how many follow them, a yes or no that they choose.",
  },
  {
    file: "apps/mobile/src/collaborations/Figures.tsx",
    name: "followers",
    reason:
      "The same yes or no, and the number that the sender attached, for the two sides of the request.",
  },
  {
    file: "apps/mobile/src/collaborations/Figures.tsx",
    name: "likes",
    reason: "The likes of a post that its author attached to a request, for its two sides.",
  },
  {
    file: "apps/mobile/src/collaborations/Figures.tsx",
    name: "views",
    reason: "The views of a post that its author attached to a request, for its two sides.",
  },
  {
    file: "apps/mobile/src/state/uploadReport.ts",
    name: "totalBytes",
    reason: "The size of the upload the person sends from this device, said only to them.",
  },
  {
    file: "apps/mobile/src/page/PageHeader.tsx",
    name: "ownerOnly",
    reason: "The header's slot for what only the owner sees. The caller decides who the owner is.",
  },
  {
    file: "apps/mobile/src/profile/OwnProfileScreen.tsx",
    name: "ownerOnly",
    reason: "The signed-in account's own profile, which only that account opens.",
  },
  {
    file: "apps/mobile/src/profile/OwnProfileScreen.tsx",
    name: "useOwnProfile",
    reason: "The own profile loads the owner's header, numbers and posts through this hook.",
  },
  {
    file: "apps/mobile/src/profile/useOwnProfile.ts",
    name: "useOwnProfile",
    reason: "Declares the hook that loads the signed-in account's own profile.",
  },
  {
    file: "apps/mobile/src/profile/useOwnProfile.ts",
    name: "OwnNumbers",
    reason: "Holds the owner's numbers for the own profile only.",
  },
  {
    file: "apps/mobile/src/profile/useOwnProfile.ts",
    name: "readOwnNumbers",
    reason: "Reads the owner's numbers from GET /social/me, which answers only the owner.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "OwnNumbers",
    reason: "Declares the type of the owner's numbers, as the hub's CountsView.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "readOwnNumbers",
    reason: "The signed-in account's API, which signs GET /social/me as that account.",
  },
  {
    file: "apps/mobile/src/profile/OwnProfileScreen.tsx",
    name: "follower_count",
    reason: "Reads the owner's follower count from GET /social/me, which answers only the owner.",
  },
  {
    file: "apps/mobile/src/profile/OwnProfileScreen.tsx",
    name: "following_count",
    reason: "Reads how many accounts the owner follows, from the same answer.",
  },
  {
    file: "apps/mobile/src/profile/OwnProfileScreen.tsx",
    name: "followedBy",
    reason:
      "The owner's follower count, shown in the header's ownerOnly slot of their own profile.",
  },
  {
    file: "apps/mobile/src/profile/OwnProfileScreen.tsx",
    name: "follows",
    reason: "How many accounts the owner follows, in the same ownerOnly slot.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "readPeople",
    reason: "Signs GET /social/followers and /social/following, which answer only the owner.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "removeFollower",
    reason: "Signs DELETE /social/followers/{account}, which only the owner may send.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "following",
    reason:
      "The hub's FollowView: whether the signer follows one account, a yes or no " +
      "answered only to the signer. It is not a count.",
  },
  {
    file: "apps/mobile/src/people/PeopleList.tsx",
    name: "readPeople",
    reason: "The owner's own lists, which only the own profile opens.",
  },
  {
    file: "apps/mobile/src/people/PeopleList.tsx",
    name: "removeFollower",
    reason: "Removes a follower from the owner's own list of followers.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "readLikes",
    reason: "Signs GET /social/post-likes, which tells the signer only its own likes.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "likes",
    reason: "The hub's LikesView: the signer's own yes or no for each post it asked about.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "liked",
    reason: "The hub's LikeView: whether the signer likes one post, a yes or no, not a count.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "setLike",
    reason: "Signs PUT and DELETE /social/post-likes/{post_id}: the signer's own like.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "readFollowedStories",
    reason:
      "Signs GET /stories/following: which accounts the signer follows have a live story, " +
      "answered only to the signer, with no number.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "readLikers",
    reason: "Signs GET /social/post-likes/{post_id}/likers, which answers only the author.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "readLikedStories",
    reason:
      "Signs GET /social/story-likes: the ids of the stories the signer likes, with no number.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "setStoryLike",
    reason: "Signs PUT and DELETE /social/story-likes/{story_id}: the signer's own like.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "readStoryLikers",
    reason:
      "Signs GET /social/story-likes/{story_id}/likers: the author, or how many for its organisation's members.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "total",
    reason: "The hub's LikersPage.total, read only from the author's list of likers.",
  },
  {
    file: "apps/mobile/src/state/likes.ts",
    name: "readLikes",
    reason: "The like store reads the account's own likes of the posts its screens show.",
  },
  {
    file: "apps/mobile/src/state/likes.ts",
    name: "setLike",
    reason: "The like store sends the account's own like or its taking back.",
  },
  {
    file: "apps/mobile/src/state/accountStores.ts",
    name: "likes",
    reason: "Holds the like store, which keeps the account's own yes or no per post.",
  },
  {
    file: "apps/mobile/src/state/accountStores.ts",
    name: "storyLikes",
    reason: "The like store for stories: the account's own yes or no per story.",
  },
  {
    file: "apps/mobile/src/state/likedStories.ts",
    name: "readLikedStories",
    reason: "Reads which live stories the account likes, for its own hearts.",
  },
  {
    file: "apps/mobile/src/state/likedStories.ts",
    name: "setStoryLike",
    reason: "Sends the account's own like of a story or its taking back.",
  },
  {
    file: "apps/mobile/src/stories/StoriesScreen.tsx",
    name: "storyLikes",
    reason: "The like store, for the account's own like control on another's story.",
  },
  {
    file: "apps/mobile/src/feed/FeedScreen.tsx",
    name: "likes",
    reason: "The like store, for the account's own like control on each feed post.",
  },
  {
    file: "apps/mobile/src/people/AccountPage.tsx",
    name: "likes",
    reason: "The like store, for the account's own like control on each post of the page.",
  },
  {
    file: "apps/mobile/src/feed/useEntryItems.tsx",
    name: "likes",
    reason: "The like store, for the account's own like control on each post of a mixed list.",
  },
  {
    file: "apps/mobile/src/members/PublicPage.tsx",
    name: "likes",
    reason: "The like store, to take a post that is gone off the page.",
  },
  {
    file: "apps/mobile/src/projects/MembersPostsScreen.tsx",
    name: "likes",
    reason: "The like store, to take a post that is gone off the page.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "readPageFollowers",
    reason: "Signs GET /social/pages/{page}, which answers only members of the page.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "follower_count",
    reason: "The hub's PageView, from the same answer.",
  },
  {
    file: "apps/mobile/src/members/WayToPage.tsx",
    name: "readPageFollowers",
    reason: "How many follow a page, on the screen only its members open.",
  },
  {
    file: "apps/mobile/src/members/WayToPage.tsx",
    name: "count",
    reason: "The value of that number in its sentence.",
  },
  {
    file: "apps/mobile/src/comments/PostAbove.tsx",
    name: "likes",
    reason: "The like store, for the account's own like control on the post of the page.",
  },
  {
    file: "apps/mobile/src/comments/CommentsScreen.tsx",
    name: "likes",
    reason: "The like store, which says when the post of the page is gone.",
  },
  {
    file: "apps/mobile/src/explore/ExploreScreen.tsx",
    name: "likes",
    reason: "The like store, to take a post that is gone out of the sample.",
  },
  {
    file: "apps/mobile/src/people/PeopleList.tsx",
    name: "readLikers",
    reason: "The author's list of who likes one of its posts, which only the own profile opens.",
  },
  {
    file: "apps/mobile/src/organisations/VoiceNumbers.tsx",
    name: "readLikers",
    reason: "How many like a post of an organisation, which the hub answers only its members.",
  },
  {
    file: "apps/mobile/src/organisations/VoiceNumbers.tsx",
    name: "readStoryLikers",
    reason: "How many like a story of an organisation, which the hub answers only its members.",
  },
  {
    file: "apps/mobile/src/organisations/VoiceNumbers.tsx",
    name: "total",
    reason: "That number, on the screen that only its members open.",
  },
  {
    file: "apps/mobile/src/organisations/VoiceNumbers.tsx",
    name: "count",
    reason: "The value of that number in its sentence.",
  },
  {
    file: "apps/mobile/src/people/PeopleList.tsx",
    name: "readStoryLikers",
    reason: "The author's list of who likes one of its stories, which only the own viewer opens.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "readBlocks",
    reason: "Signs GET /social/blocks, which answers only the signer's own blocks.",
  },
  {
    file: "apps/mobile/src/people/BlockedList.tsx",
    name: "readBlocks",
    reason: "The owner's blocked accounts list, which only the own profile opens.",
  },
  {
    file: "apps/mobile/src/state/blocks.ts",
    name: "readBlocks",
    reason: "The owner's blocks, kept private in the store to leave those accounts out of lists.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "readOwnViews",
    reason:
      "Signs GET /posts/views and /stories/views, which answer only its author, or editors and above of its organisation.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "counts",
    reason: "The hub's ViewCounts: the views of the signer's own posts or stories.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "views",
    reason: "The number of one of them.",
  },
  {
    file: "apps/mobile/src/organisations/VoiceNumbers.tsx",
    name: "OwnViews",
    reason: "The views of a post or a story, which the hub answers only to editors and above.",
  },
  {
    file: "apps/mobile/src/views/OwnViews.tsx",
    name: "OwnViews",
    reason: "Declares the line with the number, for the screens that only the author opens.",
  },
  {
    file: "apps/mobile/src/views/OwnViews.tsx",
    name: "readOwnViews",
    reason: "Reads the number for that line.",
  },
  {
    file: "apps/mobile/src/views/OwnViews.tsx",
    name: "count",
    reason: "The value of the number in its sentence.",
  },
  {
    file: "apps/mobile/src/views/OwnViews.tsx",
    name: "views",
    reason: "Holds the number the hub answered last.",
  },
  {
    file: "apps/mobile/src/views/OwnViews.tsx",
    name: "setViews",
    reason: "Sets it.",
  },
  {
    file: "apps/mobile/src/people/PeopleList.tsx",
    name: "OwnViews",
    reason: "The views of the author's own post, above the list that answers only its author.",
  },
  {
    file: "apps/mobile/src/stories/StoriesScreen.tsx",
    name: "OwnViews",
    reason: "The views of the account's own story, which only that account's viewer shows.",
  },
  {
    file: "apps/mobile/src/people/PeopleList.tsx",
    name: "total",
    reason: "How many accounts like the author's post, shown on the author's list only.",
  },
  {
    file: "apps/mobile/src/people/PeopleList.tsx",
    name: "setTotal",
    reason: "Keeps the author's total from the page of its list that arrived last.",
  },
  {
    file: "apps/mobile/src/people/PeopleList.tsx",
    name: "count",
    reason: "The value of the author's total in the sentence of its list.",
  },
  {
    file: "apps/mobile/src/compose/ComposeScreen.tsx",
    name: "total",
    reason:
      "How many photos of the post being sent are uploaded, shown to its author while it sends.",
  },
  {
    file: "apps/mobile/src/session/controller.ts",
    name: "readUsage",
    reason:
      "Signs GET /costs/usage, which answers the caller's own usage, and that of an organisation to its owners and admins.",
  },
  {
    file: "apps/mobile/src/footprint/store.ts",
    name: "stored_byte_seconds",
    reason: "Reads the owner's stored byte-seconds from the hub's answer.",
  },
  {
    file: "apps/mobile/src/footprint/store.ts",
    name: "storedByteSeconds",
    reason: "Holds the owner's stored byte-seconds for the footprint screen.",
  },
  {
    file: "apps/mobile/src/footprint/store.ts",
    name: "served_bytes",
    reason: "Reads the owner's served bytes from the hub's answer.",
  },
  {
    file: "apps/mobile/src/footprint/store.ts",
    name: "servedBytes",
    reason: "Holds the owner's served bytes for the footprint screen.",
  },
  {
    file: "apps/mobile/src/footprint/FootprintScreen.tsx",
    name: "storedByteSeconds",
    reason: "The footprint screen reads the owner's stored byte-seconds to format and show them.",
  },
  {
    file: "apps/mobile/src/footprint/FootprintScreen.tsx",
    name: "servedBytes",
    reason: "The footprint screen reads the owner's served bytes to format and show them.",
  },
  {
    file: "apps/mobile/src/footprint/store.ts",
    name: "readUsage",
    reason: "Calls the signed read of the owner's usage for the footprint screen.",
  },
  {
    file: "apps/mobile/src/footprint/format.ts",
    name: "count",
    reason: "The plural variable of the message for an amount under 1,000 bytes.",
  },
  {
    file: "apps/mobile/src/account/succession.ts",
    name: "count",
    reason: "The plural variable of what closes with the person's own account, said to them.",
  },
  {
    file: "apps/mobile/src/notifications/notifications.ts",
    name: "follower",
    reason: "The one account that a notification to the person names.",
  },
  {
    file: "apps/mobile/src/notifications/NotificationsScreen.tsx",
    name: "follower",
    reason: "Shows that one account, to the person it followed.",
  },
  {
    file: "apps/mobile/src/statements/sentences.ts",
    name: "reach",
    reason: "Where a decision holds, such as in one country, not how many it reached.",
  },
  {
    file: "apps/mobile/src/statements/sentences.ts",
    name: "count",
    reason: "How many earlier removals a suspension rests on, said to the author alone.",
  },
  {
    file: "apps/mobile/src/money/GoalPanel.tsx",
    name: "total",
    reason: "The sum of money an account received, shown to that account.",
  },
  {
    file: "apps/mobile/src/money/GoalPanel.tsx",
    name: "total_public",
    reason: "Whether others may read that sum, which the account decides here.",
  },
  {
    file: "apps/mobile/src/money/Raised.tsx",
    name: "total_at_least",
    reason: "The money an account chose to show as received, rounded down, not how many gave.",
  },
  {
    file: "apps/mobile/src/money/Divided.tsx",
    name: "shares",
    reason: "Which part of a project's money each member gets, not how often anything was shared.",
  },
  {
    file: "apps/mobile/src/money/ProjectMoney.tsx",
    name: "shares",
    reason: "Whether a part of the project's money waits for the reader's yes, or is a member's.",
  },
  {
    file: "apps/mobile/src/money/SharesScreen.tsx",
    name: "shares",
    reason: "Which part of a project's money each member gets, for its members.",
  },
  {
    file: "apps/mobile/src/money/YearsPanel.tsx",
    name: "total",
    reason: "The sums of money of a year, in the owner's own statement.",
  },
];

// Names that carry the platform's own totals from GET /costs/months: the
// accounts at a month's close and the cost per account. Flagged anywhere
// but in the files of PLATFORM_TOTALS.
const PLATFORM_SLOTS = new Set([
  "accounts_at_close",
  "atClose",
  "cost_per_account_minor",
  "perAccount",
]);

/** The platform's totals by file, each with its reason, for the public pages of costs and of what was decided. */
const PLATFORM_TOTALS: readonly { file: string; name: string; reason: string }[] = [
  {
    file: "apps/mobile/src/costs/months.ts",
    name: "total_cost_minor",
    reason: "The hub's sum of a month's ledger entries: what the platform paid, not a count.",
  },
  {
    file: "apps/mobile/src/costs/months.ts",
    name: "accounts_at_close",
    reason: "Reads the platform's number of accounts at a month's close, which the hub publishes.",
  },
  {
    file: "apps/mobile/src/costs/months.ts",
    name: "atClose",
    reason: "Holds that platform total for the cost page; it names no account.",
  },
  {
    file: "apps/mobile/src/costs/months.ts",
    name: "cost_per_account_minor",
    reason: "Reads the hub's cost per account, the month's total divided once by the hub.",
  },
  {
    file: "apps/mobile/src/costs/months.ts",
    name: "perAccount",
    reason: "Holds the hub's cost per account for the cost page.",
  },
  {
    file: "apps/mobile/src/costs/CostsScreen.tsx",
    name: "atClose",
    reason: "The public cost page shows the platform's accounts at a month's close.",
  },
  {
    file: "apps/mobile/src/costs/CostsScreen.tsx",
    name: "perAccount",
    reason: "The public cost page shows the hub's cost per account.",
  },
  {
    file: "apps/mobile/src/transparency/TransparencyScreen.tsx",
    name: "total",
    reason: "How many reports or decisions a published year had, which names nobody.",
  },
];

/** The browser's own names on a media element, and expo-video's on its player, which start it and hear that it started. */
const PLAYERS = [
  "packages/ui/src/components/Player.tsx",
  "apps/mobile/src/player/PhonePlayer.tsx",
  "apps/mobile/src/recordings/webRecordings.ts",
  "apps/mobile/src/photos/webCamera.ts",
];
const ELEMENT_NAMES = ["play", "playsInline", "onPlay"];

/** Whether `found` is an owner-only name, a platform total or a media element's, in the file its list allows it in. */
function ownerOnly({ name, where }: Found): boolean {
  const file = where.replace(/:\d+$/, "");
  if (PLAYERS.includes(file) && ELEMENT_NAMES.includes(name)) return true;
  return [...OWNER_ONLY, ...PLATFORM_TOTALS, ...DIRECTORY_BANDS].some(
    (entry) => entry.file === file && entry.name === name,
  );
}

/** Where the band of somebody in the directory is named, each with its reason. */
const DIRECTORY_BANDS: readonly { file: string; name: string; reason: string }[] = [
  {
    file: "apps/mobile/src/collaborations/directory.ts",
    name: "BAND_NAMES",
    reason: "The words of the five bands.",
  },
  {
    file: "apps/mobile/src/collaborations/DirectoryScreen.tsx",
    name: "BAND_NAMES",
    reason: "The directory, whose people chose to show their band.",
  },
  {
    file: "apps/mobile/src/collaborations/DirectoryEntryScreen.tsx",
    name: "BAND_NAMES",
    reason: "The own band, before the person joins and after.",
  },
];

function countNamesIn(found: Found[]): string[] {
  const flagged = found
    .filter(({ name }) => !PLATFORM_NAMES.has(name))
    .filter((entry) => !ownerOnly(entry))
    .filter(
      ({ name, slotOnly }) =>
        OWNER_SLOTS.has(name) ||
        PLATFORM_SLOTS.has(name) ||
        name === "BAND_NAMES" ||
        (slotOnly !== true && wordsOf(name).some((word) => COUNT_WORDS.has(word))),
    )
    .map(({ name, where }) => `${where}: ${name}`);
  // A name can be found twice, as a JSX attribute and as an identifier.
  return [...new Set(flagged)];
}

/** Every .ts and .tsx file under a directory, outside tests. */
const TESTS = new Set(["__tests__", "testing"]);

function sourcesUnder(dir: string): string[] {
  return readdirSync(dir).flatMap((entry) => {
    const path = join(dir, entry);
    if (statSync(path).isDirectory()) return TESTS.has(entry) ? [] : sourcesUnder(path);
    return /\.tsx?$/.test(entry) && !/\.test\.tsx?$/.test(entry) ? [path] : [];
  });
}

const src = join(__dirname, "..");
const DIRECTORIES = [src, join(src, "../../../packages/ui/src/components")];
const FILES = DIRECTORIES.flatMap(sourcesUnder);
const root = join(src, "../../..");
const scan = (paths: string[]) =>
  countNamesIn(paths.flatMap((path) => namesIn(relative(root, path), readFileSync(path, "utf8"))));

describe("no counts in feed types or component props", () => {
  it("reads the feed, navigation, screens and every design system component", () => {
    const read = FILES.map((path) => relative(root, path));
    for (const file of [
      "apps/mobile/src/feed/FeedScreen.tsx",
      "apps/mobile/src/people/AccountPage.tsx",
      "apps/mobile/src/people/FollowControl.tsx",
      "apps/mobile/src/people/PeopleList.tsx",
      "apps/mobile/src/page/LikeControl.tsx",
      "apps/mobile/src/app/likes/[post].tsx",
      "apps/mobile/src/app/story-likes/[story].tsx",
      "apps/mobile/src/state/likes.ts",
      "apps/mobile/src/state/likedStories.ts",
      "apps/mobile/src/state/accountStores.ts",
      "apps/mobile/src/state/follows.ts",
      "apps/mobile/src/compose/ComposeScreen.tsx",
      "apps/mobile/src/navigation/AppTabBar.tsx",
      "apps/mobile/src/components/NotBuiltScreen.tsx",
      "apps/mobile/src/app/(tabs)/index.tsx",
      "apps/mobile/src/page/PageHeader.tsx",
      "apps/mobile/src/page/Timeline.tsx",
      "apps/mobile/src/profile/OwnProfileScreen.tsx",
      "apps/mobile/src/session/controller.ts",
      "packages/ui/src/components/MediaCard.tsx",
      "packages/ui/src/components/TabBar.tsx",
      "apps/mobile/src/costs/CostsScreen.tsx",
      "apps/mobile/src/costs/months.ts",
    ]) {
      expect(read).toContain(file);
    }
    const timeline = FILES.find((path) => path.endsWith("page/Timeline.tsx")) as string;
    expect(namesIn(timeline, readFileSync(timeline, "utf8")).map((p) => p.name)).toContain(
      "byline",
    );
  });

  it("finds no name like a count", () => {
    expect(scan(FILES)).toEqual([]);
  });

  // Negative controls: the real scanner on small sources that are not files.
  it.each([
    ["a type", "type Props = { likeCount: number };", "likeCount"],
    ["an interface", "interface Props { followers: number }", "followers"],
    [
      "an inline props object",
      "export function Card(props: { viewCount: number }) { return null; }",
      "viewCount",
    ],
    [
      "a destructured parameter",
      "export function Card({ likes }: Props) { return likes; }",
      "likes",
    ],
    [
      "a renamed destructured parameter",
      "export function Card({ total: shown }: Props) { return shown; }",
      "total",
    ],
    ["a JSX attribute", "const card = <MediaCard play_count={3} />;", "play_count"],
    ["a quoted property", 'type Props = { "view-count": number };', "view-count"],
    [
      "an inferred props type passed through a spread",
      "const props = { likeCount: 3 };\ntype Props = typeof props;\nconst card = <Card {...props} />;",
      "likeCount",
    ],
    [
      "a shorthand property",
      "const followers = 3;\nconst card = <Card {...{ followers }} />;",
      "followers",
    ],
    [
      "an object literal passed as a prop value",
      "const card = <Card stats={{ viewCount: 3 }} />;",
      "viewCount",
    ],
    ["a computed string key", 'const props = { ["play_count"]: 3 };', "play_count"],
    ["a computed template key", "const props = { [`totalPlays`]: 3 };", "totalPlays"],
    ["a property set by assignment", "props.likes = 3;", "likes"],
    ["a property set by a string index", 'props["reposts"] = 3;', "reposts"],
    ["a read by a string index", 'const n = answer["follower_count"];', "follower_count"],
    ["a read by a template index", "const n = answer[`views`];", "views"],
    ["a method in an object literal", "const card = { score() { return 3; } };", "score"],
    [
      "a getter passed through a spread",
      "const props = { get likeCount() { return 3; } };\nconst card = <Card {...props} />;",
      "likeCount",
    ],
    [
      "a setter in an object literal",
      "const props = { set reposts(value: number) {} };",
      "reposts",
    ],
    ["a getter in a class", "class Model { get followers() { return 3; } }", "followers"],
    ["a method in an interface", "interface Props { views(): number }", "views"],
  ])("catches a count in %s", (_, source, name) => {
    const found = countNamesIn(namesIn("fixture.tsx", source));
    expect(found.map((entry) => entry.replace(/:\d+:/, ":"))).toEqual([`fixture.tsx: ${name}`]);
  });

  it("lets the owner's numbers through only in the file that lists them", () => {
    for (const entry of OWNER_ONLY) expect(entry.reason).not.toBe("");
    const source = "const values = { followedBy: 3, follows: 1 };";
    expect(countNamesIn(namesIn("apps/mobile/src/profile/OwnProfileScreen.tsx", source))).toEqual(
      [],
    );
    expect(countNamesIn(namesIn("apps/mobile/src/page/PublicProfile.tsx", source))).toEqual([
      "apps/mobile/src/page/PublicProfile.tsx:1: followedBy",
      "apps/mobile/src/page/PublicProfile.tsx:1: follows",
    ]);
  });

  it.each([
    ["the owner-only slot on a public page", "<PageHeader ownerOnly={numbers} />", "ownerOnly"],
    ["a read of a count field", "const shown = answer.follower_count;", "follower_count"],
    ["a follows prop", "type Props = { follows: number };", "follows"],
    ["a following prop", "const card = <Card followingTotal={2} />;", "followingTotal"],
    [
      "the owner's numbers passed on without a name",
      "const own = await api.readOwnNumbers();\nconst card = own.ok && <Card {...own.value} />;",
      "readOwnNumbers",
    ],
    [
      "the type of the owner's numbers",
      'import type { OwnNumbers } from "../session/controller";',
      "OwnNumbers",
    ],
    [
      "the author's list of likers",
      "const page = await api.readLikers(postId, null);",
      "readLikers",
    ],
    ["a like prop on a post", "const card = <TextCard liked={true} />;", "liked"],
    [
      "the own profile's hook",
      "const own = useOwnProfile(api);\nconst card = <Card {...own.numbers} />;",
      "useOwnProfile",
    ],
  ])("catches %s", (_, source, name) => {
    const found = countNamesIn(namesIn("apps/mobile/src/page/Public.tsx", source));
    expect(found.map((entry) => entry.replace(/:\d+:/, ":"))).toEqual([
      `apps/mobile/src/page/Public.tsx: ${name}`,
    ]);
  });

  it("lets the platform's totals through only on the cost page", () => {
    for (const entry of PLATFORM_TOTALS) expect(entry.reason).not.toBe("");
    const source = "const shown = { accounts: month.accounts_at_close, per: perAccount };";
    expect(countNamesIn(namesIn("apps/mobile/src/costs/months.ts", source))).toEqual([]);
    expect(countNamesIn(namesIn("apps/mobile/src/page/PageHeader.tsx", source))).toEqual([
      "apps/mobile/src/page/PageHeader.tsx:1: accounts_at_close",
      "apps/mobile/src/page/PageHeader.tsx:1: perAccount",
    ]);
    expect(
      countNamesIn(
        namesIn("apps/mobile/src/costs/CostsScreen.tsx", "const n = m.total_cost_minor;"),
      ),
    ).toEqual(["apps/mobile/src/costs/CostsScreen.tsx:1: total_cost_minor"]);
  });

  it("lets through the platform names it lists, and only those", () => {
    expect(countNamesIn(namesIn("fixture.tsx", '<Svg viewBox="0 0 24 24" />'))).toEqual([]);
    expect(countNamesIn(namesIn("fixture.tsx", "<Svg viewCount={1} />"))).toEqual([
      "fixture.tsx:1: viewCount",
    ]);
  });

  it("passes names that only contain the letters of a count word", () => {
    const source = `
      type Props = { viewport: number; preview: string; account: string; overview: string };
      interface More { accountId: string; display: string; replay: boolean; plain: string }
      export function Card({ viewport, preview, account }: Props) {
        const style = { overview: 1, replay: true, ["display"]: "flex" };
        style.plain = preview;
        return <MediaCard discount={0} likelihood={viewport} {...{ account }} style={style} />;
      }
    `;
    expect(countNamesIn(namesIn("fixture.tsx", source))).toEqual([]);
  });

  it("catches the names it claims to catch", () => {
    const words = [
      "likes",
      "likeCount",
      "followers",
      "followerCount",
      "views",
      "view_count",
      "totalPlays",
      "followedBy",
      "follows",
      "followingCount",
    ];
    for (const name of words) {
      expect({ name, flagged: wordsOf(name).some((w) => COUNT_WORDS.has(w)) }).toEqual({
        name,
        flagged: true,
      });
    }
    for (const name of ["preview", "overview", "dominantColor", "label", "opened", "accountId"]) {
      expect({ name, flagged: wordsOf(name).some((w) => COUNT_WORDS.has(w)) }).toEqual({
        name,
        flagged: false,
      });
    }
  });
});
