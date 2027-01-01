import {
  Logo,
  logoSize,
  Opening,
  palettes,
  SurfaceProvider,
  Text,
  ThemeProvider,
  useTheme,
  webElement,
} from "@whitespace/ui";
import {
  type ErrorBoundaryProps,
  ThemeProvider as NavigationThemeProvider,
  Stack,
  usePathname,
} from "expo-router";
import { useLocale } from "expo-router/react-navigation";
import * as SplashScreen from "expo-splash-screen";
import { StatusBar } from "expo-status-bar";
import {
  type ComponentRef,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useIntl } from "react-intl";
import { AccessibilityInfo, AppState, Platform, StyleSheet, View } from "react-native";
import {
  SafeAreaInsetsContext,
  SafeAreaProvider,
  useSafeAreaInsets,
} from "react-native-safe-area-context";
import { COLLABORATIONS_OFFERED } from "../collaborations/offered";
import { Announcements } from "../components/Announcements";
import { RootError } from "../components/DrawingError";
import { UnloadGuard } from "../compose/UnloadGuard";
import { COSTS_PATH } from "../costs/routes";
import { AccountNotices } from "../devices/AccountNotices";
import { type Stopped, StoppedDevice } from "../devices/StoppedDevice";
import { I18nProvider } from "../i18n/I18nProvider";
import { FREE_SOFTWARE_PATH, LEGAL_PATH, TRANSPARENCY_PATH } from "../legal/routes";
import { MESSAGES_OFFERED } from "../messages/offered";
import { DocumentTitle } from "../navigation/DocumentTitle";
import { PageNeedsAccount, useWantedPage } from "../navigation/wanted";
import { Pictures } from "../page/PageAvatar";
import { OPEN_REPORT_PATH } from "../report/openReport";
import {
  isVisitor,
  needsOnboarding,
  SessionProvider,
  useSession,
} from "../session/SessionProvider";
import { storesFor } from "../state/accountStores";
import { STOP_PATH } from "../stop/token";
import { navigationTheme, useBrowserBar, useOnStage } from "../theme/navigation";

// If the native module refuses, the splash hides on its own and startup
// goes on.
SplashScreen.preventAutoHideAsync().catch(() => {});
SplashScreen.setOptions({ duration: 0, fade: false });

/**
 * When the app's JavaScript started, on the clock of performance.now(), if
 * the platform says. The browser runs the deferred entry scripts after
 * parsing the document. Native reports the bundle start in
 * `rnStartupTiming`, which the DOM types do not list.
 */
function startedAt(): number | undefined {
  if (Platform.OS === "web") {
    const entry = performance.getEntriesByType?.("navigation")[0];
    return entry !== undefined &&
      "domInteractive" in entry &&
      typeof entry.domInteractive === "number"
      ? entry.domInteractive
      : undefined;
  }
  const native: unknown =
    "rnStartupTiming" in performance ? performance.rnStartupTiming : undefined;
  return typeof native === "object" &&
    native !== null &&
    "executeJavaScriptBundleEntryPointStart" in native &&
    typeof native.executeJavaScriptBundleEntryPointStart === "number"
    ? native.executeJavaScriptBundleEntryPointStart
    : undefined;
}
const deadline = (startedAt() ?? performance.now()) + 850;

// How long a root that skips the opening waits for its first layout before it
// hides the launch screen anyway, when the deadline is nearer or has passed.
const HANDOFF_GRACE = 250;

// True once this JS runtime has shown or abandoned its opening, so a root
// the router mounts again never plays it twice. A root that skips the opening
// hides the launch screen itself, at its first layout or at the deadline, so
// the flag cannot strand it.
let launched = false;
let launchScreenHidden = false;

/** Removes the static launch screen. Safe to call any number of times. */
function hideLaunchScreen() {
  if (launchScreenHidden) return;
  launchScreenHidden = true;
  if (Platform.OS === "web") document.getElementById("launch")?.remove();
  else SplashScreen.hide();
}

const STACK_OPTIONS = { headerShown: false } as const;

/** Every screen of the stack names the browser tab while it is on screen. */
function titledScreen({ options, children }: { options: { title?: string }; children: ReactNode }) {
  return <DocumentTitle title={options.title}>{children}</DocumentTitle>;
}

/** The router shows this in place of the root layout after a drawing error in it or below. */
export function ErrorBoundary(props: ErrorBoundaryProps) {
  useEffect(hideLaunchScreen, []);
  return <RootError {...props} />;
}

export default function RootLayout() {
  return (
    <I18nProvider>
      <SessionProvider>
        <Pictures>
          <ThemedApp />
        </Pictures>
      </SessionProvider>
    </I18nProvider>
  );
}

/**
 * Provides the design system. It follows the system's light or dark setting
 * and the direction of the locale the app shows.
 */
function ThemedApp() {
  const { direction } = useLocale();
  const [opening, setOpening] = useState(() => !launched);
  const [reduced, setReduced] = useState<boolean>();
  const [visible, setVisible] = useState(!opening);
  const reveal = useCallback(() => setVisible(true), []);
  // Safe to call more than once and from any path.
  const finish = useCallback(() => {
    hideLaunchScreen();
    reveal();
    setOpening(false);
  }, [reveal]);

  useEffect(() => {
    // The time left for the launch screen, whatever else happens.
    const left = Math.max(0, deadline - performance.now());
    if (!opening) {
      // A root that skips the opening keeps the launch screen until its own
      // first layout, so no empty frame shows between the two.
      const timeout = setTimeout(hideLaunchScreen, Math.max(left, HANDOFF_GRACE));
      return () => clearTimeout(timeout);
    }
    launched = true;
    let live = true;
    // Uncover the app at the deadline even if the overlay never lays out or
    // its animation never ends.
    const timeout = setTimeout(finish, left);
    // React Native Web maps this to prefers-reduced-motion. If the system
    // cannot answer promptly, use the stationary fade.
    const fallback = setTimeout(() => setReduced(true), 80);
    const answer = (value: boolean) => {
      if (!live) return;
      clearTimeout(fallback);
      setReduced((previous) => previous ?? value);
    };
    void AccessibilityInfo.isReduceMotionEnabled().then(answer, () => answer(true));
    const subscription = AppState.addEventListener("change", (state) => {
      if (state === "background") finish();
    });
    if (Platform.OS === "web") document.addEventListener("pointerdown", finish, true);
    return () => {
      live = false;
      clearTimeout(timeout);
      clearTimeout(fallback);
      subscription.remove();
      if (Platform.OS === "web") document.removeEventListener("pointerdown", finish, true);
    };
  }, [finish, opening]);

  return (
    <ThemeProvider direction={direction} lockFont={visible}>
      <View
        testID="root"
        style={{ flex: 1 }}
        onLayout={() => {
          if (!opening) hideLaunchScreen();
        }}
        onStartShouldSetResponderCapture={() => {
          if (opening) finish();
          return false;
        }}
      >
        {/* Router supplies real insets on native and zeroes on web. */}
        {Platform.OS === "web" ? (
          <SafeAreaProvider>
            <Navigation />
          </SafeAreaProvider>
        ) : (
          <Navigation />
        )}
        {opening && (
          <Opening
            deadline={deadline}
            reducedMotion={reduced}
            onReady={hideLaunchScreen}
            onReveal={reveal}
            onDone={finish}
          >
            <Logo width={logoSize.opening} color="onLaunch" />
          </Opening>
        )}
      </View>
    </ThemeProvider>
  );
}

/**
 * Gives the screen backgrounds the colours of the frame, and the status bar
 * content that is readable on them.
 *
 * The native navigation header is off. Its title does not grow with the
 * system font size on iOS, and its bar has a fixed height, so a title that
 * did grow would be cut off. Screens show their own headings with `Text`,
 * which always follows the system font size. A screen's `title` option still
 * names the browser tab on the web, through `DocumentTitle`.
 */
function Navigation() {
  const { scheme, colors } = useTheme();
  const onStage = useOnStage();
  const edge = onStage ? palettes.dark.frame : colors.frame;
  useBrowserBar(edge);
  const insets = useSafeAreaInsets();
  const { state, actions } = useSession();
  // Another tab can put another account in place at any moment, of which this says nothing.
  const record = state.status === "signed_in" ? state.record : null;
  const [ended, setEnded] = useState<{ record: string | null; stopped: Stopped } | null>(null);
  const setStopped = useCallback(
    (stopped: Stopped | null) => setEnded(stopped && { record, stopped }),
    [record],
  );
  const stopped = ended?.record === record ? ended.stopped : null;
  const theme = useMemo(() => navigationTheme({ scheme, colors }), [scheme, colors]);
  // A notice above the screens keeps clear of the top edge for them.
  const [notice, setNotice] = useState(false);
  const below = useMemo(() => (notice ? { ...insets, top: 0 } : insets), [notice, insets]);
  // Before any list or story needs them, so the signed reads stand beside no
  // unsigned one (app README, "Decisions").
  const api = state.status === "signed_in" ? state.api : null;
  useEffect(() => {
    if (api !== null) storesFor(api).readAhead();
  }, [api]);
  // Onboarding replaces the tabs while this device can hold an account and
  // holds none that is signed in and set up. Where no account can exist, the
  // tabs show. While the session loads, which reads only this device, a
  // plain cover lies over the tabs, so they do not flash up before onboarding.
  const onboarding = needsOnboarding(state);
  const signedIn = state.status === "signed_in" && !onboarding;
  // An account that is set up, whose key this device still has to hand over.
  const isKeeping = state.status === "signed_in" && state.step === "recovery";
  const { status } = state;
  const needsAccount = useWantedPage(
    status === "loading" ? status : isVisitor(state) ? "visitor" : "other",
    status === "signed_in" ? state.api.account : null,
    signedIn,
  );
  // The public pages need nothing of this device, so no cover lies over them:
  // a link to one does not wait for the client core, and whoever was blocked
  // by a thief can still stop what the thief asked for.
  const pathname = usePathname();
  const open =
    [COSTS_PATH, TRANSPARENCY_PATH, FREE_SOFTWARE_PATH, OPEN_REPORT_PATH, STOP_PATH].some(
      (path) => path === pathname,
    ) || pathname.startsWith(LEGAL_PATH);
  const loading = state.status === "loading" && !open;
  const blocked = open ? null : stopped;
  const hidden = loading || blocked !== null;
  const covered = useRef<ComponentRef<typeof View>>(null);
  // `aria-hidden` hides the tabs from screen readers but leaves their links
  // in the focus order. `inert` takes them out of both. React Native Web
  // does not pass the attribute on, so it goes on the element itself.
  useEffect(() => {
    if (Platform.OS !== "web") return;
    webElement(covered.current)?.toggleAttribute("inert", hidden);
  }, [hidden]);
  return (
    <NavigationThemeProvider value={theme}>
      <StatusBar style={onStage || scheme === "dark" ? "light" : "dark"} />
      {(signedIn || isKeeping) && (
        <AccountNotices
          key={state.record}
          api={state.api}
          {...(isKeeping && { only: "takeover" })}
          onShown={setNotice}
          onStopped={setStopped}
        />
      )}
      <View
        ref={covered}
        style={{ flex: 1 }}
        aria-hidden={hidden}
        importantForAccessibility={hidden ? "no-hide-descendants" : "auto"}
      >
        <PageNeedsAccount value={needsAccount}>
          <SafeAreaInsetsContext value={below}>
            <Routes
              onboarding={onboarding}
              signedIn={signedIn}
              withAccount={state.status === "signed_in"}
              loading={status === "loading"}
              withPhrase={state.status === "signed_in" && state.phraseDue}
              empty={state.status === "none"}
              visitor={isVisitor(state)}
            />
          </SafeAreaInsetsContext>
        </PageNeedsAccount>
      </View>
      {/* Lists scroll to the top edge, so their text would run through the clock. */}
      <View
        style={{
          position: "absolute",
          top: 0,
          width: "100%",
          height: insets.top,
          backgroundColor: edge,
          pointerEvents: "none",
        }}
      />
      {loading && <LoadingCover />}
      {blocked !== null && state.status === "signed_in" && (
        // The hub takes no withdrawal of a pending post from this device either.
        <StoppedDevice stopped={blocked} state={state} signOut={() => void actions.signOut()} />
      )}
      {state.status === "signed_in" && <Announcements api={state.api} />}
      {state.status === "signed_in" && <UnloadGuard api={state.api} />}
    </NavigationThemeProvider>
  );
}

/** What covers the app while the session reads this device. */
function LoadingCover() {
  const theme = useTheme();
  const intl = useIntl();
  return (
    <SurfaceProvider surface="frame">
      <View
        testID="session-loading"
        style={{
          ...StyleSheet.absoluteFill,
          backgroundColor: theme.colors.frame,
          justifyContent: "center",
          padding: theme.layout.gutter,
        }}
      >
        <Text tone="muted" align="center" aria-live="polite">
          {intl.formatMessage({ id: "profile.body" })}
        </Text>
      </View>
    </SurfaceProvider>
  );
}

function Routes({
  onboarding,
  signedIn,
  withAccount,
  loading,
  withPhrase,
  empty,
  visitor,
}: {
  onboarding: boolean;
  signedIn: boolean;
  withAccount: boolean;
  loading: boolean;
  /** This device still holds the root key, for a passkey or for the recovery phrase. */
  withPhrase: boolean;
  /** This device holds no account, so one can sign in. */
  empty: boolean;
  /** The app is open for a person without an account, see `isVisitor`. */
  visitor: boolean;
}) {
  const intl = useIntl();
  return (
    <Stack screenOptions={STACK_OPTIONS} screenLayout={titledScreen}>
      {/* A start during onboarding lands on the tabs' URL, so it names
          where to go instead of the first screen that is open. The pages
          outside the tabs are open while the session loads and where no
          account can exist, so a shared link keeps its place and says why
          it cannot show yet. */}
      <Stack.Protected guard={!onboarding} redirectTo="welcome">
        <Stack.Screen name="(tabs)" />
        <Stack.Screen
          name="followers"
          options={{ title: intl.formatMessage({ id: "people.followersTitle" }) }}
        />
        <Stack.Screen
          name="following"
          options={{ title: intl.formatMessage({ id: "people.followingTitle" }) }}
        />
        <Stack.Screen
          name="blocked-accounts"
          options={{ title: intl.formatMessage({ id: "block.listTitle" }) }}
        />
        <Stack.Screen
          name="photo-computer"
          options={{ title: intl.formatMessage({ id: "computer.title" }) }}
        />
        <Stack.Screen
          name="picture-quality"
          options={{ title: intl.formatMessage({ id: "quality.title" }) }}
        />
        <Stack.Screen
          name="own-computers"
          options={{ title: intl.formatMessage({ id: "node.title" }) }}
        />
        <Stack.Screen
          name="passkeys"
          options={{ title: intl.formatMessage({ id: "passkeys.title" }) }}
        />
        <Stack.Screen
          name="email-address"
          options={{ title: intl.formatMessage({ id: "email.title" }) }}
        />
        <Stack.Screen
          name="key-off-phone"
          options={{ title: intl.formatMessage({ id: "away.title" }) }}
        />
        <Stack.Screen
          name="signed-in-devices"
          options={{ title: intl.formatMessage({ id: "devices.title" }) }}
        />
        <Stack.Screen
          name="device-content/[device]"
          options={{ title: intl.formatMessage({ id: "devices.published.title" }) }}
        />
        <Stack.Screen
          name="add-device"
          options={{ title: intl.formatMessage({ id: "approval.addTitle" }) }}
        />
        <Stack.Screen
          name="likes/[post]"
          options={{ title: intl.formatMessage({ id: "likers.title" }) }}
        />
        <Stack.Screen
          name="published-by/[content]"
          options={{ title: intl.formatMessage({ id: "publishedBy.title" }) }}
        />
        <Stack.Screen
          name="story-likes/[story]"
          options={{ title: intl.formatMessage({ id: "storyLikers.title" }) }}
        />
        <Stack.Screen
          name="post-pages/[post]"
          options={{ title: intl.formatMessage({ id: "places.title" }) }}
        />
        <Stack.Screen
          name="collection/[id]"
          options={{ title: intl.formatMessage({ id: "collections.one" }) }}
        />
        <Stack.Screen
          name="places/index"
          options={{ title: intl.formatMessage({ id: "area.title" }) }}
        />
        <Stack.Screen
          name="places/[country]"
          options={{ title: intl.formatMessage({ id: "area.title" }) }}
        />
        <Stack.Screen
          name="place/[area]"
          options={{ title: intl.formatMessage({ id: "area.one" }) }}
        />
        <Stack.Screen
          name="topic/[topic]"
          options={{ title: intl.formatMessage({ id: "topic.title" }) }}
        />
        <Stack.Screen
          name="hidden-comments/[post]"
          options={{ title: intl.formatMessage({ id: "comments.hiddenTitle" }) }}
        />
        <Stack.Screen
          name="account-stories/[account]"
          options={{ title: intl.formatMessage({ id: "stories.title" }) }}
        />
        <Stack.Screen
          name="your-organisations"
          options={{ title: intl.formatMessage({ id: "organisations.title" }) }}
        />
        <Stack.Screen
          name="organisation/[organisation]"
          options={{ title: intl.formatMessage({ id: "organisation.title" }) }}
        />
        <Stack.Screen
          name="organisation-page/[organisation]"
          options={{ title: intl.formatMessage({ id: "organisationPage.title" }) }}
        />
        <Stack.Screen
          name="organisation-blocks/[organisation]"
          options={{ title: intl.formatMessage({ id: "block.listTitle" }) }}
        />
        <Stack.Screen
          name="organisation-collections/[organisation]"
          options={{ title: intl.formatMessage({ id: "collections.voice.title" }) }}
        />
        <Stack.Screen
          name="organisation-decisions/[organisation]"
          options={{ title: intl.formatMessage({ id: "statements.voice.title" }) }}
        />
        <Stack.Screen
          name="organisation-reports/[organisation]"
          options={{ title: intl.formatMessage({ id: "reports.voice.title" }) }}
        />
        <Stack.Screen
          name="organisation-computer/[organisation]"
          options={{ title: intl.formatMessage({ id: "computer.voice.title" }) }}
        />
        <Stack.Screen
          name="organisation-export/[organisation]"
          options={{ title: intl.formatMessage({ id: "exportData.voice.title" }) }}
        />
        <Stack.Screen
          name="organisation-footprint/[organisation]"
          options={{ title: intl.formatMessage({ id: "footprint.voice.title" }) }}
        />
        <Stack.Screen
          name="organisation-inbox/[organisation]"
          options={{ title: intl.formatMessage({ id: "notifications.voice.title" }) }}
        />
        <Stack.Screen
          name="organisation-posts/[organisation]"
          options={{ title: intl.formatMessage({ id: "voicePosts.title" }) }}
        />
        <Stack.Screen
          name="organisation-projects/[organisation]"
          options={{ title: intl.formatMessage({ id: "projects.voice.title" }) }}
        />
        <Stack.Screen
          name="organisation-key/[organisation]"
          options={{ title: intl.formatMessage({ id: "mainKey.title" }) }}
        />
        <Stack.Screen
          name="organisation-devices/[organisation]"
          options={{ title: intl.formatMessage({ id: "voiceDevices.title" }) }}
        />
        <Stack.Screen
          name="new-organisation"
          options={{ title: intl.formatMessage({ id: "newOrganisation.title" }) }}
        />
        <Stack.Screen
          name="your-projects"
          options={{ title: intl.formatMessage({ id: "projects.title" }) }}
        />
        <Stack.Screen
          name="project/[project]"
          options={{ title: intl.formatMessage({ id: "project.title" }) }}
        />
        <Stack.Screen
          name="project-page/[project]"
          options={{ title: intl.formatMessage({ id: "projectPage.title" }) }}
        />
        <Stack.Screen
          name="members-posts/[project]"
          options={{ title: intl.formatMessage({ id: "membersPosts.title" }) }}
        />
        <Stack.Screen
          name="project-posts/[project]"
          options={{ title: intl.formatMessage({ id: "projectPosts.title" }) }}
        />
        <Stack.Screen
          name="new-project"
          options={{ title: intl.formatMessage({ id: "newProject.title" }) }}
        />
      </Stack.Protected>
      <Stack.Protected guard={!onboarding && MESSAGES_OFFERED}>
        <Stack.Screen
          name="your-messages"
          options={{ title: intl.formatMessage({ id: "messages.title" }) }}
        />
        <Stack.Screen
          name="message-backup"
          options={{ title: intl.formatMessage({ id: "messages.backup.title" }) }}
        />
        <Stack.Screen
          name="conversation/[account]"
          options={{ title: intl.formatMessage({ id: "messages.tabTitle" }) }}
        />
        <Stack.Screen
          name="report/messages/[place]"
          options={{ title: intl.formatMessage({ id: "report.messagesTitle" }) }}
        />
        <Stack.Screen
          name="group/[group]"
          options={{ title: intl.formatMessage({ id: "messages.group.tabTitle" }) }}
        />
        <Stack.Screen
          name="group-members/[group]"
          options={{ title: intl.formatMessage({ id: "messages.group.people" }) }}
        />
        <Stack.Screen
          name="new-group"
          options={{ title: intl.formatMessage({ id: "messages.group.new" }) }}
        />
      </Stack.Protected>
      <Stack.Protected guard={!onboarding && COLLABORATIONS_OFFERED}>
        <Stack.Screen
          name="working-together"
          options={{ title: intl.formatMessage({ id: "collaborations.title" }) }}
        />
        <Stack.Screen
          name="organisation-paid/[organisation]"
          options={{ title: intl.formatMessage({ id: "money.paid.title" }) }}
        />
        <Stack.Screen
          name="open-to-work"
          options={{ title: intl.formatMessage({ id: "collaborations.directory.title" }) }}
        />
        <Stack.Screen
          name="open-to-work-entry"
          options={{ title: intl.formatMessage({ id: "collaborations.directory.own" }) }}
        />
        <Stack.Screen
          name="request-terms/[request]"
          options={{ title: intl.formatMessage({ id: "collaborations.terms.title" }) }}
        />
        <Stack.Screen
          name="request-parts/[request]"
          options={{ title: intl.formatMessage({ id: "collaborations.parts.title" }) }}
        />
        <Stack.Screen
          name="new-draft/[request]"
          options={{ title: intl.formatMessage({ id: "collaborations.draft.title" }) }}
        />
        <Stack.Screen
          name="request-draft/[request]"
          options={{ title: intl.formatMessage({ id: "collaborations.draft.title" }) }}
        />
        <Stack.Screen
          name="report/request/[request]"
          options={{ title: intl.formatMessage({ id: "report.requestTitle" }) }}
        />
        <Stack.Screen
          name="ask/[handle]"
          options={{ title: intl.formatMessage({ id: "collaborations.ask.open" }) }}
        />
        <Stack.Screen
          name="ask-organisation/[organisation]"
          options={{ title: intl.formatMessage({ id: "collaborations.ask.open" }) }}
        />
      </Stack.Protected>
      <Stack.Protected guard={!onboarding && COLLABORATIONS_OFFERED && MESSAGES_OFFERED}>
        <Stack.Screen
          name="request-messages/[request]"
          options={{ title: intl.formatMessage({ id: "collaborations.thread.title" }) }}
        />
      </Stack.Protected>
      {/* What people share: a device without an account reads these too. */}
      <Stack.Protected guard={!onboarding || visitor} redirectTo="welcome">
        <Stack.Screen
          name="u/[handle]"
          options={{ title: intl.formatMessage({ id: "accountPage.tabTitle" }) }}
        />
        <Stack.Screen
          name="post-comments/[post]"
          options={{ title: intl.formatMessage({ id: "comments.title" }) }}
        />
        <Stack.Screen
          name="supporters/[account]"
          options={{ title: intl.formatMessage({ id: "money.supporters.title" }) }}
        />
      </Stack.Protected>
      {/* Open while the session loads, so a reload keeps the form's place;
          the cover hides it until then. */}
      <Stack.Protected guard={signedIn || loading} redirectTo="welcome">
        <Stack.Screen
          name="edit-profile"
          options={{ title: intl.formatMessage({ id: "editProfile.title" }) }}
        />
        <Stack.Screen
          name="new-recovery-words"
          options={{ title: intl.formatMessage({ id: "replace.title" }) }}
        />
        <Stack.Screen
          name="report/[post]"
          options={{ title: intl.formatMessage({ id: "report.title" }) }}
        />
        <Stack.Screen
          name="report/story/[story]"
          options={{ title: intl.formatMessage({ id: "report.storyTitle" }) }}
        />
        <Stack.Screen
          name="report/profile/[account]"
          options={{ title: intl.formatMessage({ id: "report.profileTitle" }) }}
        />
        <Stack.Screen
          name="report/organisation/[organisation]"
          options={{ title: intl.formatMessage({ id: "report.organisationTitle" }) }}
        />
        <Stack.Screen
          name="report/project/[project]"
          options={{ title: intl.formatMessage({ id: "report.projectTitle" }) }}
        />
        <Stack.Screen
          name="receive-money"
          options={{ title: intl.formatMessage({ id: "money.receive.title" }) }}
        />
        <Stack.Screen
          name="support-received"
          options={{ title: intl.formatMessage({ id: "money.received.title" }) }}
        />
        <Stack.Screen
          name="support-given"
          options={{ title: intl.formatMessage({ id: "money.given.title" }) }}
        />
        <Stack.Screen
          name="support-monthly"
          options={{ title: intl.formatMessage({ id: "money.monthly.title" }) }}
        />
        <Stack.Screen
          name="organisation-money/[organisation]"
          options={{ title: intl.formatMessage({ id: "money.receive.title" }) }}
        />
        <Stack.Screen
          name="organisation-support/[organisation]"
          options={{ title: intl.formatMessage({ id: "money.organisation.received" }) }}
        />
        <Stack.Screen
          name="project-support/[project]"
          options={{ title: intl.formatMessage({ id: "money.project.received" }) }}
        />
        <Stack.Screen
          name="project-shares/[project]"
          options={{ title: intl.formatMessage({ id: "money.shares.title" }) }}
        />
        <Stack.Screen
          name="support-project/[project]"
          options={{ title: intl.formatMessage({ id: "money.give.tabTitle" }) }}
        />
        <Stack.Screen
          name="support-organisation/[organisation]"
          options={{ title: intl.formatMessage({ id: "money.give.tabTitle" }) }}
        />
        <Stack.Screen
          name="support/[handle]"
          options={{ title: intl.formatMessage({ id: "money.give.tabTitle" }) }}
        />
        <Stack.Screen
          name="support-platform"
          options={{ title: intl.formatMessage({ id: "money.platform.title" }) }}
        />
        <Stack.Screen
          name="new-story"
          options={{ title: intl.formatMessage({ id: "storyWriter.title" }) }}
        />
      </Stack.Protected>
      <Stack.Protected guard={onboarding}>
        <Stack.Screen
          name="welcome"
          options={{ title: intl.formatMessage({ id: "welcome.tabTitle" }) }}
        />
      </Stack.Protected>
      {/* From a visitor's page no welcome screen lies below, and the profile
          step after signing in shows there. */}
      <Stack.Protected guard={empty} redirectTo="welcome">
        <Stack.Screen
          name="sign-in"
          options={{ title: intl.formatMessage({ id: "signIn.title" }) }}
        />
        <Stack.Screen
          name="sign-in-with-phrase"
          options={{ title: intl.formatMessage({ id: "signIn.title" }) }}
        />
        <Stack.Screen
          name="sign-in-with-device"
          options={{ title: intl.formatMessage({ id: "approval.useTitle" }) }}
        />
        <Stack.Screen
          name="way-back"
          options={{ title: intl.formatMessage({ id: "wayBack.title" }) }}
        />
      </Stack.Protected>
      <Stack.Protected guard={withPhrase}>
        <Stack.Screen
          name="recovery-phrase"
          options={{ title: intl.formatMessage({ id: "account.keepTitle" }) }}
        />
      </Stack.Protected>
      {/* Any signed-in device can sign out, also during onboarding: a hub
          that no longer accepts the device's key stops the profile step.
          The screens below the account screen open there too. They stay open
          while the session loads, so a reload keeps its place. */}
      <Stack.Protected guard={withAccount || loading} redirectTo="welcome">
        <Stack.Screen
          name="account"
          options={{ title: intl.formatMessage({ id: "account.title" }) }}
        />
        <Stack.Screen
          name="export-data"
          options={{ title: intl.formatMessage({ id: "exportData.title" }) }}
        />
        <Stack.Screen
          name="who-can-see"
          options={{ title: intl.formatMessage({ id: "readers.title" }) }}
        />
        <Stack.Screen
          name="in-collections"
          options={{ title: intl.formatMessage({ id: "collections.mine.title" }) }}
        />
        <Stack.Screen
          name="kept-stories"
          options={{ title: intl.formatMessage({ id: "keptStories.title" }) }}
        />
        <Stack.Screen
          name="decisions"
          options={{ title: intl.formatMessage({ id: "statements.title" }) }}
        />
        <Stack.Screen
          name="reports"
          options={{ title: intl.formatMessage({ id: "reports.title" }) }}
        />
        <Stack.Screen
          name="inbox"
          options={{ title: intl.formatMessage({ id: "notifications.title" }) }}
        />
        <Stack.Screen name="news" options={{ title: intl.formatMessage({ id: "news.title" }) }} />
        <Stack.Screen
          name="footprint"
          options={{ title: intl.formatMessage({ id: "footprint.title" }) }}
        />
      </Stack.Protected>
      {/* Closed while the session loads, so no link lands somebody here. */}
      <Stack.Protected guard={withAccount}>
        <Stack.Screen
          name="delete-account"
          options={{ title: intl.formatMessage({ id: "deleteAccount.title" }) }}
        />
      </Stack.Protected>
      {/* The platform's costs, its transparency report, its operator's legal texts, a report without
          an account, the page that stops a way back, the licences, an invitation link and the way back from
          the payment provider are public: open in every state. A guard that
          closes falls back to the first open route in the router's order
          (groups, then shorter names), so a public route needs a name longer
          than "welcome", as "stop/index" is. */}
      <Stack.Screen
        name="platform-costs"
        options={{ title: intl.formatMessage({ id: "costs.title" }) }}
      />
      <Stack.Screen
        name="transparency-report"
        options={{ title: intl.formatMessage({ id: "transparency.title" }) }}
      />
      <Stack.Screen name="legal-texts/[document]" />
      <Stack.Screen
        name="invitation"
        options={{ title: intl.formatMessage({ id: "welcome.invitation" }) }}
      />
      <Stack.Screen
        name="report-content"
        options={{ title: intl.formatMessage({ id: "openReport.title" }) }}
      />
      <Stack.Screen
        name="stop/index"
        options={{ title: intl.formatMessage({ id: "stop.title" }) }}
      />
      <Stack.Screen
        name="from-provider/receiving"
        options={{ title: intl.formatMessage({ id: "money.title" }) }}
      />
      <Stack.Screen
        name="from-provider/support"
        options={{ title: intl.formatMessage({ id: "money.title" }) }}
      />
      <Stack.Screen
        name="free-software"
        options={{ title: intl.formatMessage({ id: "freeSoftware.title" }) }}
      />
    </Stack>
  );
}
