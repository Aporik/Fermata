import { accountFixture } from "../account/fixture";
import { ChannelsApp } from "../channels/channels-app";
import { channelFixtures } from "../channels/fixture";
import { downloadsFixture } from "../downloads/fixture";
import sample from "../fixtures/channel.json";
import longNames from "../fixtures/long-names.json";
import { importFixtures } from "../import/fixture";
import { ImportScreen } from "../import/import-screen";
import { libraryFixtures } from "../library/fixture";
import { liveFixture } from "../live/fixture";
import { onboardingFixtures } from "../onboarding/fixture";
import { organizeFixture } from "../organize/fixture";
import { transcriptFixture } from "../player/transcripts/fixture";
import { chatFixture } from "../player/chat/fixture";
import { translationFixture } from "../player/translation/fixture";
import { ytDlpFixture } from "../settings/fixture";
import { FirstRun } from "../onboarding/first-run";
import { ChannelScreen } from "../ui/channel-screen";
import type { ChannelSource } from "../ui/channel-source";
import { ConfirmDialog } from "../ui/components/dialog";
import { ToastHost } from "../ui/components/toast";
import { type FrameSource, WindowFrame } from "../ui/layout/window-frame";
import { mount } from "../ui/mount";
import { Drafts } from "./drafts/app";
import { Gallery } from "./gallery";

let attempts = 0;

const channels: Record<string, ChannelSource> = {
  sample: { load: async () => sample },
  "long-names": { load: async () => longNames },
  loading: { load: () => new Promise(() => {}) },
  "fails-once": {
    load: async () => {
      if (attempts++ === 0) throw new Error("Fixture failure");
      return sample;
    },
  },
};

const search = new URLSearchParams(location.search);
const variant = search.get("variant");
const theme = search.get("theme");
if (theme === "light" || theme === "dark") document.documentElement.style.colorScheme = theme;

let maximized = false;
/** Shows the title bar without a window behind it. */
const frame: FrameSource = {
  minimize: async () => {},
  toggleMaximize: async () => {
    maximized = !maximized;
    window.dispatchEvent(new Event("resize"));
  },
  close: async () => {},
  drag: async () => {},
  maximized: async () => maximized,
  coverScreen: async () => {},
};

mount(() => (
  <WindowFrame value={frame}>
    <Preview />
  </WindowFrame>
));

function Preview() {
  if (variant === "components") return <Gallery />;
  const fixture = variant ? channelFixtures[variant]?.() : undefined;
  // JSX reads a prop each time, so a fixture made inline would differ between reads.
  const downloads = downloadsFixture(variant === "downloads");
  const ytDlpSource = ytDlpFixture();
  const account = accountFixture();
  const live = liveFixture();
  const organize = organizeFixture(
    variant === "records-long" ? "long" : variant === "records-empty" ? "empty" : "some",
  );
  // Such as `?variant=channels&captions=both&translation=memory#play/5`.
  const translation = translationFixture({
    transcripts: transcriptFixture(),
    messages: chatFixture(),
    state: search.get("translation"),
    captions: search.get("captions"),
    chat: search.get("chat"),
  });
  // The preview has no log folder.
  const openLogs = () => Promise.resolve();
  if (fixture)
    return (
      <>
        <ChannelsApp
          {...fixture}
          imports={importFixtures.import()}
          library={libraryFixtures.library()}
          downloads={downloads}
          ytDlpSource={ytDlpSource}
          live={live}
          account={account}
          organize={organize}
          translation={translation}
          openLogs={openLogs}
        />
        <ConfirmDialog />
        <ToastHost />
      </>
    );
  const onboarding = variant ? onboardingFixtures[variant]?.() : undefined;
  if (onboarding) {
    const channels = channelFixtures.channels();
    return (
      <>
        <FirstRun
          source={onboarding}
          account={account}
          channels={channels.channels}
          plans={channels.plans}
        >
          <ChannelsApp
            {...channels}
            imports={importFixtures.import()}
            library={libraryFixtures.library()}
            downloads={downloads}
            ytDlpSource={ytDlpSource}
            live={live}
            account={account}
            organize={organize}
            translation={translation}
            openLogs={openLogs}
          />
        </FirstRun>
        <ConfirmDialog />
        <ToastHost />
      </>
    );
  }
  const library = variant ? libraryFixtures[variant]?.() : undefined;
  if (library || variant?.startsWith("playlist")) {
    const loading = variant?.endsWith("-loading");
    const empty = variant?.endsWith("-empty");
    const lists = organizeFixture(empty ? "empty" : "some");
    if (loading) lists.collections = () => new Promise(() => {});
    const source =
      library ??
      libraryFixtures[loading ? "library-loading" : empty ? "library-empty" : "library"]();
    const app = channelFixtures.channels();
    if (!location.hash)
      location.hash = variant?.startsWith("playlists")
        ? "playlists"
        : variant?.startsWith("playlist")
          ? `playlist/${variant === "playlist-missing" ? "missing" : "pl-winter"}`
          : "search";
    return (
      <>
        <ChannelsApp
          {...app}
          imports={importFixtures.import()}
          library={source}
          downloads={downloads}
          ytDlpSource={ytDlpSource}
          live={live}
          account={account}
          organize={lists}
          translation={translation}
          openLogs={openLogs}
        />
        <ConfirmDialog />
        <ToastHost />
      </>
    );
  }
  const imports = variant ? importFixtures[variant]?.() : undefined;
  if (imports) return <ImportScreen source={imports} />;
  if (variant) return <ChannelScreen source={channels[variant]} />;
  return <Drafts />;
}
