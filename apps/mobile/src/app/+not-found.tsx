import { Link, Stack, useTheme } from "expo-router";
import { useIntl } from "react-intl";
import { StyleSheet, Text, View } from "react-native";

export default function NotFoundScreen() {
  const intl = useIntl();
  const { colors } = useTheme();
  return (
    <View style={styles.container}>
      <Stack.Screen options={{ title: intl.formatMessage({ id: "notFound.title" }) }} />
      <Text style={[styles.body, { color: colors.text }]}>
        {intl.formatMessage({ id: "notFound.body" })}
      </Text>
      <Link href="/" style={[styles.body, { color: colors.primary }]}>
        {intl.formatMessage({ id: "notFound.home" })}
      </Link>
    </View>
  );
}

const styles = StyleSheet.create({
  container: { padding: 24, gap: 12 },
  body: { fontSize: 17 },
});
