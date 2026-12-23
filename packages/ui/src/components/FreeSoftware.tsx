import { useCallback, useEffect, useState } from "react";
import { Linking, View } from "react-native";
import { useTheme } from "../theme/ThemeProvider";
import { Notice } from "./Notice";
import { PillButton } from "./PillButton";
import { phoneNotices } from "./phoneNotices";
import { Text } from "./Text";

// scripts/notices.mjs writes the file. On the web it is a chunk of its own,
// which only this page loads.
const read = async () => {
  const file = (await import("../../licenses/generated/notices.json")).default;
  return { ...file, notices: [...file.notices, ...(await phoneNotices())] };
};
type Notices = Awaited<ReturnType<typeof read>>;

type Word = "own" | "version" | "source" | "others" | "text" | "loading" | "failed" | "retry";
type Say = (word: Word, values?: Readonly<Record<string, string>>) => string;

/**
 * The licence of Whitespace, the way to its source and the version of this
 * build, and the notices of the free software in it. `say` gives each text
 * in the person's language.
 *
 * `source` is where the source of this build is, by default the repository of
 * Whitespace, and `version` its commit or release. Without a version the page
 * names none.
 */
export function FreeSoftware(props: {
  say: Say;
  source: string | undefined;
  version: string | undefined;
}) {
  const { say, version } = props;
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
  const source = props.source || file.source;
  const openSource = () => void Linking.openURL(source).catch(() => undefined);
  return (
    <>
      <Text>{say("own")}</Text>
      {version ? <Text>{say("version", { version })}</Text> : null}
      <View style={{ flexDirection: "row" }}>
        <PillButton role="link" label={say("source")} href={source} onPress={openSource} />
      </View>
      <Licence text={file.licence} label={say("text")} name={`${say("text")}: Whitespace`} />
      <Text>{say("others")}</Text>
      {file.notices.map(({ packages, text }, index) => (
        <Licence
          key={`${packages[0]} ${text}`}
          packages={packages.join(", ")}
          text={text}
          label={say("text")}
          // Texts can share their first package, so the number tells them apart.
          name={`${say("text")} ${index + 1}: ${packages[0]}`}
        />
      ))}
    </>
  );
}

/** One licence text, which shows on a press: together the texts are long. */
function Licence(props: { packages?: string; text: string; label: string; name: string }) {
  const theme = useTheme();
  const [open, setOpen] = useState(false);
  return (
    <View style={{ gap: theme.space.sm }}>
      {props.packages !== undefined && <Text variant="label">{props.packages}</Text>}
      <View style={{ flexDirection: "row" }}>
        <PillButton
          label={props.label}
          name={props.name}
          expanded={open}
          onPress={() => setOpen(!open)}
        />
      </View>
      {open && <Text variant="caption">{props.text}</Text>}
    </View>
  );
}
