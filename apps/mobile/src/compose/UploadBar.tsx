import { Text, useTheme } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ProgressBar } from "../components/ProgressBar";
import { formatBytes } from "../footprint/format";
import { useSnapshot } from "../state/accountStores";
import type { Upload, UploadReport } from "../state/uploadReport";

/** The upload that is under way. It alone is drawn anew as each part arrives. */
export function UploadLine({ report }: { report: UploadReport }) {
  const upload = useSnapshot(report);
  return upload && <UploadBar upload={upload} />;
}

/** How far the upload of a video or a sound is. Not live: `UploadReport` says what is worth a sentence. */
export function UploadBar({ upload: { arrived, size, again } }: { upload: Upload }) {
  const intl = useIntl();
  const theme = useTheme();
  const state = intl.formatMessage(
    { id: "compose.upload.state" },
    { arrived: formatBytes(intl, BigInt(arrived)), size: formatBytes(intl, BigInt(size)) },
  );
  return (
    <View testID="upload" style={{ gap: theme.space.xs }}>
      {again && <Text>{intl.formatMessage({ id: "compose.upload.again" })}</Text>}
      <Text>{state}</Text>
      <ProgressBar
        label={intl.formatMessage({ id: "compose.upload.bar" })}
        percent={size === 0 ? 0 : Math.floor((arrived / size) * 100)}
        state={state}
      />
    </View>
  );
}
