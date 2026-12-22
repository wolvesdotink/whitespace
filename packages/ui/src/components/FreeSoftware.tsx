import { useCallback, useEffect, useState } from "react";
import { Linking, View } from "react-native";
import { useTheme } from "../theme/ThemeProvider";
import { Notice } from "./Notice";
import { PillButton } from "./PillButton";
import { Text } from "./Text";

// scripts/notices.mjs writes the file. On the web it is a chunk of its own,
// which only this page loads.
const read = async () => (await import("../../licenses/generated/notices.json")).default;
type Notices = Awaited<ReturnType<typeof read>>;

type Word = "own" | "source" | "others" | "text" | "loading" | "failed" | "retry";

/**
 * The licence of Whitespace, the way to its source, and the notices of the
 * free software in it. `say` gives each text in the person's language.
 */
export function FreeSoftware({ say }: { say: (word: Word) => string }) {
  const [file, setFile] = useState<Notices | "loading" | "failed">("loading");
  const load = useCallback(() => {
    setFile("loading");
    read().then(setFile, () => setFile("failed"));
  }, []);
  useEffect(load, [load]);
  if (file === "loading") return <Text aria-live="polite">{say("loading")}</Text>;
  if (file === "failed") {
    return <Notice text={say("failed")} action={{ label: say("retry"), onPress: load }} />;
  }
  const open = () => void Linking.openURL(file.source).catch(() => undefined);
  return (
    <>
      <Text>{say("own")}</Text>
      <View style={{ flexDirection: "row" }}>
        <PillButton role="link" label={say("source")} href={file.source} onPress={open} />
      </View>
      <Text>{say("others")}</Text>
      {file.notices.map((notice) => (
        <Licence key={notice.packages.join()} {...notice} label={say("text")} />
      ))}
    </>
  );
}

/** The packages under one licence text, which shows on a press: together the texts are long. */
function Licence({ packages, text, label }: Notices["notices"][number] & { label: string }) {
  const theme = useTheme();
  const [open, setOpen] = useState(false);
  return (
    <View style={{ gap: theme.space.sm, alignItems: "flex-start" }}>
      <Text variant="label">{packages.join(", ")}</Text>
      <PillButton
        label={label}
        name={`${label}: ${packages[0]}`}
        expanded={open}
        onPress={() => setOpen(!open)}
      />
      {open && <Text variant="caption">{text}</Text>}
    </View>
  );
}
