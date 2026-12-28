import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { Platform, View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { HeldChoice, type HeldSetting } from "../components/HeldChoice";
import { ProblemNotice } from "../components/ProblemNotice";
import { formatBytes } from "../footprint/format";
import { KeepStep } from "../highlights/KeepStep";
import { useLinkTo } from "../navigation/useLinkTo";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome, StoryContent } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import { ARCHIVE_MAX_BYTES, type KeptStory, type StoryArchive } from "../state/storyArchive";
import { AskedStep } from "./AskedStep";
import { localPicture } from "./localPicture";
import { PREVIEW_HEIGHT, StoryFrame } from "./StoryFrame";

/** How many stories the page shows at first, and how many more each press adds. */
const PAGE = 10;

const choice = (answer: Outcome<boolean>): Outcome<"on" | "off"> =>
  answer.ok ? { ok: true, value: answer.value ? "on" : "off" } : answer;

const KEEPING: HeldSetting<"on" | "off"> = {
  choices: [
    { value: "off", label: "keptStories.off", holds: "keptStories.nowOff" },
    { value: "on", label: "keptStories.on", holds: "keptStories.nowOn" },
  ],
  read: async (api) => choice(await storesFor(api).archive.read()),
  save: async (api, wanted) => choice(await storesFor(api).archive.turn(wanted === "on")),
};

const MEANS = [
  "keptStories.alone",
  "keptStories.what",
  "keptStories.ends",
  ...(Platform.OS === "web" ? (["keptStories.browser"] as const) : []),
] as const;

/** The account screen's way to `KeptStoriesScreen`. */
export function KeptStoriesPanel({ disabled }: { disabled: boolean }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <Panel gap="lg">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "keptStories.title" })}
      </Text>
      <Text>{intl.formatMessage({ id: "keptStories.accountBody" })}</Text>
      <PillButton
        label={intl.formatMessage({ id: "keptStories.link" })}
        {...linkTo("/kept-stories")}
        disabled={disabled}
      />
    </Panel>
  );
}

/**
 * The person's own stories that this device keeps, newest first, and the
 * choice whether it keeps the next ones. Turning it off deletes nothing:
 * each copy has its own "Delete", and "Delete all" is a control of its own.
 * Each asks first.
 */
export function KeptStoriesScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const theme = useTheme();
  const leave = useLeave("/account");
  const { archive, announcer } = storesFor(api);
  const kept = useSnapshot(archive);
  const [shown, setShown] = useState(PAGE);
  const heading = useRef<FocusTarget>(null);
  const stories = kept.kind === "ready" ? kept.stories : [];
  // The control leaves with what it deleted.
  const deleted = (answer: Outcome<null>, all: boolean) => {
    if (answer.ok) {
      announcer.say(all ? "keptStories.allDeleted" : "keptStories.deleted");
      focus(heading.current);
    }
    return answer;
  };
  return (
    <ActionScreen testID="kept-stories" back={leave}>
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "keptStories.title" })}
      </Text>
      <Panel gap="lg">
        <HeldChoice
          api={api}
          setting={KEEPING}
          question="keptStories.question"
          description={MEANS}
          testID="keeping"
        />
      </Panel>
      {kept.kind === "ready" && (
        <Panel gap="lg">
          <View ref={heading} tabIndex={-1}>
            <Text variant="title" level={2}>
              {intl.formatMessage({ id: "keptStories.listTitle" })}
            </Text>
          </View>
          {stories.length === 0 ? (
            <Text testID="kept-none">{intl.formatMessage({ id: "keptStories.none" })}</Text>
          ) : (
            <Text testID="kept-room">
              {intl.formatMessage(
                { id: "keptStories.room" },
                {
                  used: formatBytes(intl, BigInt(kept.bytes)),
                  most: formatBytes(intl, BigInt(ARCHIVE_MAX_BYTES)),
                },
              )}
            </Text>
          )}
          <View style={{ gap: theme.space.xl }}>
            {stories.slice(0, shown).map((story) => (
              <KeptStoryEntry
                key={story.id}
                api={api}
                story={story}
                onDelete={async () => deleted(await archive.remove(story.id), false)}
              />
            ))}
          </View>
          {stories.length > shown && (
            <PillButton
              label={intl.formatMessage({ id: "keptStories.more" })}
              onPress={() => setShown(shown + PAGE)}
            />
          )}
          {stories.length > 0 && (
            <AskedStep
              label={intl.formatMessage({ id: "keptStories.deleteAll" })}
              question={intl.formatMessage({ id: "keptStories.deleteAllConfirm" })}
              onGo={async () => deleted(await archive.clear(), true)}
            />
          )}
        </Panel>
      )}
    </ActionScreen>
  );
}

const VIDEO = "video/mp4";
/** The height of the frame of a video, which leaves its slider room between the other controls. */
const VIDEO_HEIGHT = 560;

/** A kept story as the frame shows it. Its video is read once somebody plays it. */
function contentOf({ id, text, photo, video }: KeptStory, archive: StoryArchive): StoryContent {
  if (photo === null) return { kind: "text", text };
  const { words, altText } = photo;
  const picture = localPicture(id, photo);
  if (!video) return { kind: "image", words, image: picture };
  const file = async () => {
    const bytes = await archive.video(id);
    return bytes === null ? null : new Blob([new Uint8Array(bytes)], { type: VIDEO });
  };
  const recording = {
    ...{ medium: "video" as const, original: null, title: "", altText, picture },
    ...{ ratio: 9 / 16, seconds: video.durationMillis / 1000, removed: false, open: { file } },
  };
  return { kind: "video", words, recording, signed: null };
}

/** What of a story is text: its own, or the words over its photo or video and the description. */
const textOf = ({ text, photo }: KeptStory): string =>
  (photo === null ? [text] : [photo.words?.text ?? "", photo.altText])
    .filter((part) => part !== "")
    .join("\n\n");

function KeptStoryEntry({
  api,
  story,
  onDelete,
}: {
  api: AccountApi;
  story: KeptStory;
  onDelete: () => Promise<Outcome<null>>;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const { archive, keptImages, keeper } = storesFor(api);
  const [problem, setProblem] = useState<Problem | null>(null);
  const { photo, video } = story;
  const text = textOf(story);
  const at = new Date(story.at * 1000);
  const date = intl.formatDate(at, { dateStyle: "long", timeStyle: "short" });
  const { saveFile } = api;
  const save = async (part: "photo" | "video" | "text") => {
    setProblem(null);
    try {
      const bytes =
        part === "text" ? new TextEncoder().encode(`${text}\n`) : await archive[part](story.id);
      if (bytes === null) throw new Error("the file is gone");
      const [ending, mediaType] = {
        text: ["txt", "text/plain"] as const,
        photo: ["jpg", photo?.mediaType ?? "image/jpeg"] as const,
        video: ["mp4", VIDEO] as const,
      }[part];
      const name = `whitespace-story-${at.toISOString().slice(0, 10)}.${ending}`;
      await saveFile?.({ name, mediaType, bytes });
    } catch {
      setProblem({ kind: "storage" });
    }
  };
  return (
    <View
      role="group"
      aria-label={intl.formatMessage({ id: "keptStories.of" }, { date })}
      testID="kept-story"
      style={{ gap: theme.space.sm }}
    >
      <View style={{ height: video ? VIDEO_HEIGHT : PREVIEW_HEIGHT }}>
        <StoryFrame
          store={keptImages}
          content={contentOf(story, archive)}
          advertised={story}
          caption={date}
          label={intl.formatMessage({ id: "keptStories.of" }, { date })}
          testID="kept-frame"
        />
      </View>
      {problem !== null && <ProblemNotice problem={problem} />}
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        {saveFile !== undefined && photo !== null && (
          <PillButton
            label={intl.formatMessage({
              id: video ? "keptStories.saveVideo" : "keptStories.savePhoto",
            })}
            onPress={() => void save(video ? "video" : "photo")}
          />
        )}
        {saveFile !== undefined && text !== "" && (
          <PillButton
            label={intl.formatMessage({ id: "keptStories.saveText" })}
            onPress={() => void save("text")}
          />
        )}
      </View>
      <KeepStep
        api={api}
        video={video !== undefined}
        copied
        words={photo !== null && photo.words !== null}
        keep={() => keeper.keepCopy(story)}
      />
      <AskedStep
        label={intl.formatMessage({ id: "keptStories.delete" })}
        question={intl.formatMessage({ id: "keptStories.deleteConfirm" })}
        onGo={onDelete}
      />
    </View>
  );
}

/** Whether this device keeps stories of the account now, for a question about what deletes them. */
export function useHoldsKept(api: AccountApi): boolean {
  const { archive } = storesFor(api);
  useEffect(() => void archive.read(), [archive]);
  const kept = useSnapshot(archive);
  return kept.kind === "ready" && kept.stories.length > 0;
}
