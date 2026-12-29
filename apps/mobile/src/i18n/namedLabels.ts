// Buttons whose name for screen readers says more than their visible label
// (`PillButton`'s `name`), as pairs of messages. The name holds the label's
// words in every language, so speech input finds the button by what it
// shows; messages.test.ts checks each pair in each catalogue.

import type { MessageId } from "@whitespace/i18n";

export const NAMED_LABELS = {
  /** The toggle of a month's entries on the cost page, with the month in its name. */
  showEntries: { label: "costs.showEntered", name: "costs.showEnteredName" },
  hideEntries: { label: "costs.hideEntered", name: "costs.hideEnteredName" },
  /** A photo's buttons in the composer, with the photo's place in their names. */
  photoFrame: { label: "compose.photo.frame", name: "compose.photo.frameName" },
  photoEarlier: { label: "compose.photo.earlier", name: "compose.photo.earlierName" },
  photoLater: { label: "compose.photo.later", name: "compose.photo.laterName" },
  photoRemove: { label: "compose.photo.remove", name: "compose.photo.removeName" },
  /** The button that takes the video or the sound out of the post, with the file's name in its name. */
  recordingRemove: { label: "compose.photo.remove", name: "compose.recording.removeName" },
  /**
   * The button that opens a complaint, named with what its entry's heading
   * shows: the day and time of the decision, or of the report.
   */
  complain: { label: "complaint.open", name: "complaint.openName" },
  complainReport: { label: "complaint.open", name: "complaint.openNameReport" },
  /** The link that reports another account's post, with its author in its name. */
  report: { label: "report.open", name: "report.openName" },
  /** The link that reports another account's comment, with its writer in its name. */
  reportComment: { label: "report.open", name: "report.openCommentName" },
  /** The button that opens the field for an answer to another account's story, with its author in its name. */
  answerStory: { label: "stories.answer", name: "stories.answerName" },
  /** The button that asks to report another account's story, with its author in its name. */
  reportStory: { label: "report.open", name: "report.openStoryName" },
  /** The link that reports another account's profile, with its display name in its name. */
  reportProfile: { label: "report.open", name: "report.openProfileName" },
  /** The link that reports the page of an organisation, with its name in its name. */
  reportOrganisation: { label: "report.open", name: "report.openOrganisationName" },
  /** The same for the page of a project. */
  reportProject: { label: "report.open", name: "report.openOrganisationName" },
  /** The same for a request to work together, with its title in its name. */
  reportRequest: { label: "report.open", name: "report.openRequestName" },
  /** The buttons that hide a comment under the own post and show it again, with its writer in their names. */
  hideComment: { label: "comments.hide", name: "comments.hideName" },
  showComment: { label: "comments.showAgain", name: "comments.showAgainName" },
  /** The buttons that pin a comment under the own post and take its pin away. */
  pinComment: { label: "comments.pin", name: "comments.pinName" },
  unpinComment: { label: "comments.unpin", name: "comments.unpinName" },
  /** The buttons on an own comment, with the start of its text in their names. */
  rephraseComment: { label: "comments.rephrase", name: "comments.rephraseName" },
  resendComment: { label: "comments.resend", name: "comments.resendName" },
  /** The answers to an invitation, with the organisation in their names. */
  acceptInvitation: { label: "organisations.accept", name: "organisations.acceptName" },
  declineInvitation: { label: "organisations.decline", name: "organisations.declineName" },
  /** The button that takes an organisation out of a project, with the project in its name. */
  leaveProject: { label: "project.leave", name: "projects.voice.leaveName" },
  /** The button that ends that the person acts for an organisation in a project, with the project in its name. */
  stopActing: { label: "projects.acting.stop", name: "projects.acting.stopName" },
  /** The buttons that name a member of an organisation for a project, or take that back, with their name. */
  nameForProject: { label: "projects.named.add", name: "projects.named.addName" },
  unnameForProject: { label: "projects.named.takeBack", name: "projects.named.takeBackName" },
  /** The link from an organisation's projects to the shares of one, with the project in its name. */
  moneyOfProject: { label: "money.shares.title", name: "money.shares.titleName" },
  /** The button that chooses a found organisation to invite, with its name and website in its name. */
  chooseOrganisation: { label: "projects.invite.choose", name: "projects.invite.chooseName" },
  /** The button that withdraws an invitation, with the invited person in its name. */
  withdrawInvitation: { label: "organisation.withdraw", name: "organisation.withdrawName" },
  /** The link to the form that asks somebody to work together, with their name in its name. */
  askToWork: { label: "collaborations.ask.open", name: "collaborations.ask.openName" },
  /** The answers to a request to work together, with its title in their names. */
  acceptRequest: { label: "collaborations.accept", name: "collaborations.acceptName" },
  declineRequest: { label: "collaborations.decline", name: "collaborations.declineName" },
  /** The way to a post whose numbers stand in a request, with the title of the request in its name. */
  openCountedPost: {
    label: "collaborations.figures.openPost",
    name: "collaborations.figures.openPostName",
  },
  /** The button that takes back a sent request, with its title in its name. */
  takeBackRequest: { label: "collaborations.takeBack", name: "collaborations.takeBackName" },
  /** The link to the terms of an accepted request, with its title in its name. */
  openTerms: { label: "collaborations.terms.open", name: "collaborations.terms.openName" },
  /** The button that takes back a yes to a person's own computer, with their name in its name. */
  askAboutNode: { label: "node.askAgain", name: "node.askAgainName" },
  /** The button that opens a payment's receipt, with the amount and the time in its name. */
  receipt: { label: "money.receipt.title", name: "money.receipt.name" },
  /** The link from a payment for agreed work to the parts, with the same in its name. */
  paidParts: { label: "collaborations.parts.open", name: "money.paid.openParts" },
  /** The button that stops a monthly support, with its amount and whom it is for in its name. */
  stopMonthly: { label: "money.monthly.stop", name: "money.monthly.stopName" },
  /** The button that takes back an entry of what a project's fund was spent on, with the entry in its name. */
  takeSpentBack: { label: "money.fund.takeBack", name: "money.fund.takeBackName" },
  /** The button that takes the giver's name off a list, with whose list it is in its name. */
  takeNameOff: { label: "money.supporters.takeOff", name: "money.supporters.takeOffName" },
  /** The buttons that choose somebody for a group and take them out again, with their name in the names. */
  addToGroup: { label: "messages.group.add", name: "messages.group.addName" },
  removeFromGroup: { label: "messages.group.remove", name: "messages.group.removeName" },
  /** The button that closes the note that an own comment is published, with its first words in its name. */
  seenComment: { label: "comments.seen", name: "comments.seenName" },
  /** The buttons beside a post whose place the hub did not take, with the place in their names. */
  placeAgain: { label: "area.placeAgain", name: "area.placeAgainName" },
  leaveUnplaced: { label: "area.leaveUnplaced", name: "area.leaveUnplacedName" },
  /** The way to something that a device published, and the button that deletes it, with its first words in their names. */
  openPublished: { label: "devices.published.open", name: "devices.published.openName" },
  deletePublished: { label: "devices.published.delete", name: "devices.published.deleteName" },
  appealComment: { label: "comments.appeal", name: "comments.appealName" },
  /** The same beside the decision about it, with the time of the decision in its name. */
  askPerson: { label: "comments.appeal", name: "statements.review.askName" },
} as const satisfies Record<string, { label: MessageId; name: MessageId }>;
