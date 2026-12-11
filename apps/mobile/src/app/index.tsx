import { Stack, useTheme } from "expo-router";
import { useIntl } from "react-intl";
import { ScrollView, StyleSheet, Text } from "react-native";

export default function HomeScreen() {
  const intl = useIntl();
  const { colors } = useTheme();
  const text = { color: colors.text };
  return (
    <ScrollView contentContainerStyle={styles.container}>
      <Stack.Screen options={{ title: intl.formatMessage({ id: "app.name" }) }} />
      <Text role="heading" style={[styles.title, text]}>
        {intl.formatMessage({ id: "home.title" })}
      </Text>
      <Text style={[styles.body, text]}>{intl.formatMessage({ id: "home.body" })}</Text>
      <Text style={[styles.body, text]}>
        {intl.formatMessage({ id: "home.postCount" }, { count: 0 })}
      </Text>
      <Text style={[styles.body, text]}>
        {intl.formatMessage({ id: "home.today" }, { today: new Date() })}
      </Text>
    </ScrollView>
  );
}

const styles = StyleSheet.create({
  container: { padding: 24, gap: 12 },
  title: { fontSize: 28, fontWeight: "600", textAlign: "auto" },
  body: { fontSize: 17, textAlign: "auto" },
});
