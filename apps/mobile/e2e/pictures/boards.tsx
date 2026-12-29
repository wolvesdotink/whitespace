// What the pictures show: the app's own screens over the worst-case content,
// and on `parts` the components that none of these screens has.

import type { MessageId } from "@whitespace/i18n";
import {
  Avatar,
  Checkbox,
  EmptyState,
  IconButton,
  List,
  MediaCard,
  Notice,
  Panel,
  Pill,
  PillButton,
  Screen,
  SurfaceProvider,
  TabBar,
  Text,
  TextField,
  TextLink,
  useTheme,
} from "@whitespace/ui";
import type { ComponentType } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import {
  EMOJI_NAME,
  HEBREW_NAME,
  LONG_NAME,
  LONG_RTL_NAME,
  PANORAMA,
  SCREENSHOT,
  VERY_DARK,
  VERY_LIGHT,
} from "../../../../packages/ui/src/fixtures";
import { CommentsScreen } from "../../src/comments/CommentsScreen";
import { ProblemNotice } from "../../src/components/ProblemNotice";
import { ComposeScreen } from "../../src/compose/ComposeScreen";
import { PhotoDraft } from "../../src/compose/PhotoDraft";
import { FeedScreen } from "../../src/feed/FeedScreen";
import { TABS } from "../../src/navigation/tabs";
import { Confirm } from "../../src/onboarding/Confirm";
import { PicturesContext } from "../../src/page/PageAvatar";
import { AccountPage } from "../../src/people/AccountPage";
import type { StoryContent } from "../../src/session/controller";
import { storesFor } from "../../src/state/accountStores";
import type { DraftPhoto } from "../../src/state/draft";
import { picturesFor } from "../../src/state/pictures";
import { StoryFrame } from "../../src/stories/StoryFrame";
import type { BoardName } from "./names";
import { NOW } from "./names";
import { DISCUSSED, PERSON_HANDLE, photoOf, uriOf, worstCase } from "./world";

const api = worstCase();
const nothing = () => undefined;

const withPictures = (Board: ComponentType): ComponentType =>
  function Pictured() {
    return (
      <PicturesContext value={picturesFor(api)}>
        <Board />
      </PicturesContext>
    );
  };

function Compose() {
  return <ComposeScreen api={api} />;
}

/** A story's frame, width over height. */
const STORY = 9 / 16;

const STORIES: readonly [string, StoryContent][] = [
  [
    "light",
    { kind: "image", image: photoOf("light", STORY), words: { place: "top", text: LONG_NAME } },
  ],
  [
    "dark",
    {
      kind: "image",
      image: photoOf("dark", STORY),
      words: { place: "bottom", text: LONG_RTL_NAME },
    },
  ],
  ["panorama", { kind: "image", image: photoOf("panorama", STORY), words: null }],
  ["text", { kind: "text", text: `${LONG_NAME}\n${LONG_RTL_NAME}` }],
];

function Stories() {
  const { images } = storesFor(api);
  const theme = useTheme();
  return (
    <Screen>
      <View style={{ gap: theme.space.lg }}>
        {STORIES.map(([name, content]) => (
          <View key={name} style={{ height: 420 }}>
            <StoryFrame
              content={content}
              caption={LONG_RTL_NAME}
              label={name}
              marks={{
                paidPartnership: name === "light",
                paidBy: { name: LONG_NAME },
                cameBackAt: name === "light" ? NOW : null,
              }}
              store={images}
              testID={name}
            />
          </View>
        ))}
      </View>
    </Screen>
  );
}

const copyOf = (name: "grey" | "screenshot", altText: string): DraftPhoto => {
  const { width = 1, height = 1 } = photoOf(name).hints ?? {};
  return {
    ...{ key: name, name: `${name}.png`, aspect: null, altText },
    copy: {
      ...{ kind: "ready", contentId: name, size: 1, mediaType: "image/png", width, height },
      ...{ aspect: name === "grey" ? 1 : 4, uri: uriOf(name) },
    },
  };
};

function Photos() {
  const theme = useTheme();
  const photos = [copyOf("grey", ""), copyOf("screenshot", LONG_RTL_NAME)];
  return (
    <Screen>
      <Panel gap="xl">
        {photos.map((photo, i) => (
          <PhotoDraft
            key={photo.key}
            photo={photo}
            place={i + 1}
            of={photos.length}
            editable
            maxHeight={theme.touch.min * 6}
            problem={null}
            onAltText={nothing}
            onAspect={nothing}
            onMove={nothing}
            onRemove={nothing}
          />
        ))}
      </Panel>
    </Screen>
  );
}

function Parts() {
  const intl = useIntl();
  const theme = useTheme();
  const say = (id: MessageId) => intl.formatMessage({ id });
  return (
    <>
      <Screen endSpace={theme.space.xl * 4}>
        <View style={{ gap: theme.space.lg }}>
          {[
            { ratio: PANORAMA, color: VERY_LIGHT, uri: uriOf("light") },
            { ratio: SCREENSHOT, color: VERY_DARK, uri: uriOf("dark") },
            { ratio: 1, color: "#8A8A86", uri: undefined },
          ].map(({ ratio, color, uri }) => (
            <MediaCard
              key={color}
              {...(uri !== undefined && { uri })}
              aspectRatio={ratio}
              dominantColor={color}
              label={color}
              top={({ scrim }) => <Pill scrim={scrim}>{LONG_NAME}</Pill>}
              bottom={({ scrim }) => (
                <Pill scrim={scrim} icon="heart">
                  {HEBREW_NAME}
                </Pill>
              )}
              caption={<Text>{LONG_RTL_NAME}</Text>}
            />
          ))}
          <Panel>
            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
              {[LONG_NAME, HEBREW_NAME, EMOJI_NAME].map((name) => (
                <Avatar key={name} name={name} size="page" />
              ))}
            </View>
            <TextField label={say("comments.label")} value={LONG_RTL_NAME} onChangeText={nothing} />
            <TextField
              label={LONG_NAME}
              value={LONG_NAME}
              hint={say("links.hint")}
              error={say("compose.photo.making")}
              onChangeText={nothing}
              multiline
            />
            <TextField label={LONG_NAME} value={HEBREW_NAME} onChangeText={nothing} disabled />
            <Checkbox label={LONG_NAME} hint={LONG_RTL_NAME} checked onChange={nothing} />
            <Checkbox label={LONG_RTL_NAME} checked={false} onChange={nothing} disabled />
            <List items={[LONG_NAME, LONG_RTL_NAME]} />
            <Notice text={LONG_NAME} action={{ label: say("common.tryAgain"), onPress: nothing }} />
            <ProblemNotice problem={{ kind: "unreachable" }} />
            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
              <PillButton label={LONG_NAME} onPress={nothing} variant="primary" />
              <PillButton label={LONG_RTL_NAME} onPress={nothing} />
              <PillButton label={say("common.back")} onPress={nothing} disabled />
              <IconButton icon="back" label={say("common.back")} onPress={nothing} />
              <IconButton icon="message" label={say("common.back")} onPress={nothing} mark />
            </View>
            <Text>
              <TextLink href="/" onPress={nothing}>
                {LONG_NAME}
              </TextLink>
            </Text>
          </Panel>
          <EmptyState
            icon="camera"
            title={LONG_NAME}
            body={LONG_RTL_NAME}
            action={{ label: say("common.tryAgain"), onPress: nothing }}
          />
          <SurfaceProvider surface="frame">
            <Confirm
              question={LONG_NAME}
              confirmLabel={say("commentMenu.delete")}
              cancelLabel={say("common.back")}
              onConfirm={nothing}
              onCancel={nothing}
              inScroll
            />
          </SurfaceProvider>
        </View>
      </Screen>
      <TabBar
        items={TABS.map(({ name, label, icon }, i) => ({
          ...{ key: name, label: say(label), icon, mark: i === 1 },
        }))}
        selectedKey={TABS[0].name}
        onSelect={nothing}
        positionLabel={({ label }) => label}
      />
    </>
  );
}

export const BOARDS = {
  feed: withPictures(() => <FeedScreen api={api} />),
  person: withPictures(() => <AccountPage api={api} handle={PERSON_HANDLE} />),
  comments: withPictures(() => <CommentsScreen api={api} post={DISCUSSED} />),
  compose: withPictures(Compose),
  photos: withPictures(Photos),
  stories: withPictures(Stories),
  parts: withPictures(Parts),
} satisfies Record<BoardName, ComponentType>;
