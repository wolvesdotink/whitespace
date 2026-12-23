import { createApiClient } from "@whitespace/api-client";
import { ADMIN_MESSAGES } from "@whitespace/i18n/admin";
import { ErrorScreen, PillButton, Screen, Text, ThemeProvider, useTheme } from "@whitespace/ui";
import { router, Slot, usePathname } from "expo-router";
import { View } from "react-native";
import { DeviceProvider, type Me, useDevice } from "../device/DeviceProvider";
import { buildHub } from "../device/hub";
import { AdminIntl, localeNow, useText } from "../i18n";
import { ForgetDevice } from "../screens/ForgetDevice";
import { Steps } from "../screens/Steps";
import { sectionsFor } from "../staff/sections";

const CONTACT_TIMEOUT_MS = 15_000;

/**
 * The router shows this in place of the root layout after a drawing error in
 * it or below. "Load again" opens the overview, not the page that failed.
 */
export function ErrorBoundary() {
  const language = localeNow();
  const words = ADMIN_MESSAGES[language];
  return (
    <ErrorScreen
      words={{
        sentence: words["error.body"],
        again: words["error.again"],
        contact: words["error.contact"],
        loading: words.loading,
        noContact: words["error.no_contact"],
      }}
      onAgain={() => location.assign("/")}
      readContact={async () => {
        const hub = buildHub();
        if (hub === null) return null;
        const path = { document: "contact", language } as const;
        const answer = await createApiClient({ baseUrl: hub.baseUrl }).get(
          "/legal/{document}/{language}",
          { path, signal: AbortSignal.timeout(CONTACT_TIMEOUT_MS) },
        );
        return answer.ok ? answer.data.blocks : null;
      }}
    />
  );
}

export default function RootLayout() {
  return (
    <AdminIntl>
      {/* The admin app ships English and German, both left to right. */}
      <ThemeProvider direction="ltr">
        <DeviceProvider>
          <Shell />
        </DeviceProvider>
      </ThemeProvider>
    </AdminIntl>
  );
}

/**
 * The steps until the hub accepts this device, then the sections its roles
 * allow. The page of free software stands outside: it opens to everyone.
 */
function Shell() {
  const t = useText();
  const { step, announcement } = useDevice();
  const open = usePathname() === "/free-software";
  const signedIn = step.kind === "signed_in";
  const href = open ? "/" : "/free-software";
  return (
    <>
      <Screen>
        {signedIn ? <SignedIn me={step.me} /> : open ? <Slot /> : <Steps step={step} />}
        {/* The navigation of a signed-in member leads on from that page. */}
        {!(signedIn && open) && (
          <View style={{ alignItems: "flex-start" }}>
            <PillButton
              role="link"
              href={href}
              onPress={() => router.navigate(href)}
              label={t(open ? "free_software.back" : "free_software.title")}
            />
          </View>
        )}
      </Screen>
      <View
        testID="announcement"
        aria-live="polite"
        pointerEvents="none"
        style={{ position: "absolute", width: 1, height: 1, overflow: "hidden", opacity: 0 }}
      >
        {announcement !== null && <Text key={announcement.id}>{t(announcement.text)}</Text>}
      </View>
    </>
  );
}

/**
 * The navigation holds the overview and each section the member's
 * permissions allow, from the hub's answer and nothing else. The hub checks
 * every request anyway: hiding a link guards nothing.
 */
function SignedIn({ me }: { me: Me }) {
  const t = useText();
  const theme = useTheme();
  const links = [
    { href: "/" as const, label: t("home.title") },
    ...sectionsFor(me.permissions).map((section) => ({
      href: section.href,
      label: t(section.label),
    })),
  ];
  return (
    <>
      <View
        role="navigation"
        aria-label={t("nav.label")}
        style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}
      >
        {links.map(({ href, label }) => (
          <PillButton
            key={href}
            role="link"
            href={href}
            onPress={() => router.navigate(href)}
            label={label}
          />
        ))}
      </View>
      <Slot />
      <ForgetDevice />
    </>
  );
}
