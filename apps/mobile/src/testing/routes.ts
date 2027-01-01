// The app's routes for expo-router's renderRouter in tests. Not a route
// file itself: it sits outside src/app.
import RootLayout from "../app/_layout";
import NotFoundScreen from "../app/+not-found";
import TabsLayout from "../app/(tabs)/_layout";
import CreateScreen from "../app/(tabs)/create";
import ExploreScreen from "../app/(tabs)/explore";
import HomeScreen from "../app/(tabs)/index";
import ProfileScreen from "../app/(tabs)/profile";
import AccountScreen from "../app/account";
import StoriesScreen from "../app/account-stories/[account]";
import AddDeviceRoute from "../app/add-device";
import AskScreen from "../app/ask/[handle]";
import AskOrganisationScreen from "../app/ask-organisation/[organisation]";
import BlockedAccountsScreen from "../app/blocked-accounts";
import CollectionRoute from "../app/collection/[id]";
import ConversationScreen from "../app/conversation/[account]";
import DecisionsScreen from "../app/decisions";
import DeleteAccountScreen from "../app/delete-account";
import DeviceContentScreen from "../app/device-content/[device]";
import EditProfileScreen from "../app/edit-profile";
import EmailRoute from "../app/email-address";
import ExportDataScreen from "../app/export-data";
import FollowersScreen from "../app/followers";
import FollowingScreen from "../app/following";
import FootprintScreen from "../app/footprint";
import FreeSoftwareScreen from "../app/free-software";
import GroupScreen from "../app/group/[group]";
import GroupMembersScreen from "../app/group-members/[group]";
import HiddenCommentsScreen from "../app/hidden-comments/[post]";
import InCollectionsRoute from "../app/in-collections";
import NotificationsScreen from "../app/inbox";
import InvitationScreen from "../app/invitation";
import KeptStoriesRoute from "../app/kept-stories";
import LegalRoute from "../app/legal-texts/[document]";
import LikersScreen from "../app/likes/[post]";
import MembersPostsScreen from "../app/members-posts/[project]";
import MessageBackupScreen from "../app/message-backup";
import NewDraftScreen from "../app/new-draft/[request]";
import NewGroupScreen from "../app/new-group";
import NewOrganisationScreen from "../app/new-organisation";
import NewProjectScreen from "../app/new-project";
import NewRecoveryWordsScreen from "../app/new-recovery-words";
import NewStoryScreen from "../app/new-story";
import NewsRoute from "../app/news";
import DirectoryRoute from "../app/open-to-work";
import DirectoryEntryRoute from "../app/open-to-work-entry";
import OrganisationScreen from "../app/organisation/[organisation]";
import OrganisationBlocksScreen from "../app/organisation-blocks/[organisation]";
import OrganisationCollectionsRoute from "../app/organisation-collections/[organisation]";
import OrganisationComputerScreen from "../app/organisation-computer/[organisation]";
import OrganisationDecisionsScreen from "../app/organisation-decisions/[organisation]";
import OrganisationDevicesScreen from "../app/organisation-devices/[organisation]";
import OrganisationExportScreen from "../app/organisation-export/[organisation]";
import OrganisationFootprintScreen from "../app/organisation-footprint/[organisation]";
import OrganisationInboxScreen from "../app/organisation-inbox/[organisation]";
import OrganisationKeyScreen from "../app/organisation-key/[organisation]";
import OrganisationPageScreen from "../app/organisation-page/[organisation]";
import OrganisationPaidScreen from "../app/organisation-paid/[organisation]";
import OrganisationPostsScreen from "../app/organisation-posts/[organisation]";
import OrganisationProjectsScreen from "../app/organisation-projects/[organisation]";
import OrganisationReportsScreen from "../app/organisation-reports/[organisation]";
import OwnComputersScreen from "../app/own-computers";
import PhotoComputerRoute from "../app/photo-computer";
import PictureQualityScreen from "../app/picture-quality";
import PlaceRoute from "../app/place/[area]";
import CountryRoute from "../app/places/[country]";
import PlacesRoute from "../app/places/index";
import CostsScreen from "../app/platform-costs";
import CommentsScreen from "../app/post-comments/[post]";
import PostPagesScreen from "../app/post-pages/[post]";
import ProjectScreen from "../app/project/[project]";
import ProjectPageScreen from "../app/project-page/[project]";
import ProjectPostsScreen from "../app/project-posts/[project]";
import PublishedByScreen from "../app/published-by/[content]";
import RecoveryPhraseScreen from "../app/recovery-phrase";
import ReportScreen from "../app/report/[post]";
import ReportOrganisationScreen from "../app/report/organisation/[organisation]";
import ReportProfileScreen from "../app/report/profile/[account]";
import ReportProjectScreen from "../app/report/project/[project]";
import ReportRequestScreen from "../app/report/request/[request]";
import ReportStoryScreen from "../app/report/story/[story]";
import OpenReportScreen from "../app/report-content";
import ReportsScreen from "../app/reports";
import DraftScreen from "../app/request-draft/[request]";
import ThreadScreen from "../app/request-messages/[request]";
import ObjectionScreen from "../app/request-objection/[request]";
import PartsScreen from "../app/request-parts/[request]";
import TermsScreen from "../app/request-terms/[request]";
import SignInScreen from "../app/sign-in";
import SignInWithDeviceScreen from "../app/sign-in-with-device";
import SignInWithPhraseScreen from "../app/sign-in-with-phrase";
import SignedInDevicesScreen from "../app/signed-in-devices";
import StopScreen from "../app/stop";
import StoryLikersScreen from "../app/story-likes/[story]";
import SupportersScreen from "../app/supporters/[account]";
import TopicRoute from "../app/topic/[topic]";
import TransparencyScreen from "../app/transparency-report";
import AccountPageScreen from "../app/u/[handle]";
import WayBackRoute from "../app/way-back";
import WelcomeScreen from "../app/welcome";
import WhoCanSeeScreen from "../app/who-can-see";
import RequestsScreen from "../app/working-together";
import MessagesScreen from "../app/your-messages";
import OrganisationsScreen from "../app/your-organisations";
import ProjectsScreen from "../app/your-projects";

export const ROUTES = {
  _layout: RootLayout,
  "(tabs)/_layout": TabsLayout,
  "(tabs)/index": HomeScreen,
  "(tabs)/explore": ExploreScreen,
  "(tabs)/create": CreateScreen,
  "(tabs)/profile": ProfileScreen,
  "edit-profile": EditProfileScreen,
  "free-software": FreeSoftwareScreen,
  "new-story": NewStoryScreen,
  "new-recovery-words": NewRecoveryWordsScreen,
  followers: FollowersScreen,
  following: FollowingScreen,
  "blocked-accounts": BlockedAccountsScreen,
  "signed-in-devices": SignedInDevicesScreen,
  "device-content/[device]": DeviceContentScreen,
  "add-device": AddDeviceRoute,
  "own-computers": OwnComputersScreen,
  "picture-quality": PictureQualityScreen,
  "photo-computer": PhotoComputerRoute,
  "u/[handle]": AccountPageScreen,
  "supporters/[account]": SupportersScreen,
  "likes/[post]": LikersScreen,
  "story-likes/[story]": StoryLikersScreen,
  "post-comments/[post]": CommentsScreen,
  "post-pages/[post]": PostPagesScreen,
  "topic/[topic]": TopicRoute,
  "places/index": PlacesRoute,
  "places/[country]": CountryRoute,
  "place/[area]": PlaceRoute,
  "collection/[id]": CollectionRoute,
  "published-by/[content]": PublishedByScreen,
  "hidden-comments/[post]": HiddenCommentsScreen,
  "report/[post]": ReportScreen,
  "report/organisation/[organisation]": ReportOrganisationScreen,
  "report/profile/[account]": ReportProfileScreen,
  "report/project/[project]": ReportProjectScreen,
  "report/request/[request]": ReportRequestScreen,
  "report/story/[story]": ReportStoryScreen,
  "report-content": OpenReportScreen,
  "stop/index": StopScreen,
  "way-back": WayBackRoute,
  "account-stories/[account]": StoriesScreen,
  "your-organisations": OrganisationsScreen,
  "new-organisation": NewOrganisationScreen,
  "organisation/[organisation]": OrganisationScreen,
  "organisation-page/[organisation]": OrganisationPageScreen,
  "organisation-paid/[organisation]": OrganisationPaidScreen,
  "organisation-posts/[organisation]": OrganisationPostsScreen,
  "organisation-projects/[organisation]": OrganisationProjectsScreen,
  "your-messages": MessagesScreen,
  "message-backup": MessageBackupScreen,
  "conversation/[account]": ConversationScreen,
  "organisation-blocks/[organisation]": OrganisationBlocksScreen,
  "organisation-decisions/[organisation]": OrganisationDecisionsScreen,
  "organisation-reports/[organisation]": OrganisationReportsScreen,
  "organisation-devices/[organisation]": OrganisationDevicesScreen,
  "organisation-key/[organisation]": OrganisationKeyScreen,
  "organisation-computer/[organisation]": OrganisationComputerScreen,
  "organisation-export/[organisation]": OrganisationExportScreen,
  "organisation-footprint/[organisation]": OrganisationFootprintScreen,
  "organisation-inbox/[organisation]": OrganisationInboxScreen,
  "group/[group]": GroupScreen,
  "group-members/[group]": GroupMembersScreen,
  "new-group": NewGroupScreen,
  "your-projects": ProjectsScreen,
  "working-together": RequestsScreen,
  "open-to-work": DirectoryRoute,
  "open-to-work-entry": DirectoryEntryRoute,
  "ask/[handle]": AskScreen,
  "ask-organisation/[organisation]": AskOrganisationScreen,
  "request-messages/[request]": ThreadScreen,
  "request-terms/[request]": TermsScreen,
  "request-parts/[request]": PartsScreen,
  "new-draft/[request]": NewDraftScreen,
  "request-draft/[request]": DraftScreen,
  "request-objection/[request]": ObjectionScreen,
  "new-project": NewProjectScreen,
  "project/[project]": ProjectScreen,
  "project-page/[project]": ProjectPageScreen,
  "members-posts/[project]": MembersPostsScreen,
  "project-posts/[project]": ProjectPostsScreen,
  account: AccountScreen,
  footprint: FootprintScreen,
  "platform-costs": CostsScreen,
  "transparency-report": TransparencyScreen,
  invitation: InvitationScreen,
  "legal-texts/[document]": LegalRoute,
  "email-address": EmailRoute,
  "export-data": ExportDataScreen,
  news: NewsRoute,
  "kept-stories": KeptStoriesRoute,
  "who-can-see": WhoCanSeeScreen,
  "in-collections": InCollectionsRoute,
  "organisation-collections/[organisation]": OrganisationCollectionsRoute,
  decisions: DecisionsScreen,
  reports: ReportsScreen,
  inbox: NotificationsScreen,
  "delete-account": DeleteAccountScreen,
  "recovery-phrase": RecoveryPhraseScreen,
  "sign-in": SignInScreen,
  "sign-in-with-phrase": SignInWithPhraseScreen,
  "sign-in-with-device": SignInWithDeviceScreen,
  welcome: WelcomeScreen,
  "+not-found": NotFoundScreen,
};
