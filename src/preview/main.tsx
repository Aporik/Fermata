import { accountFixture } from "../account/fixture";
import { ChannelsApp } from "../channels/channels-app";
import { channelFixtures } from "../channels/fixture";
import { downloadsFixture } from "../downloads/fixture";
import { workFixture } from "../downloads/work-fixture";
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
import { Gallery } from "./gallery";
import { SceneSwitch } from "./scene-switch";
import { slow } from "./slow";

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
const variant = search.get("variant") ?? "channels";
const delay = Number(search.get("delay"));
const theme = search.get("theme");
/** What is wrong or set in the app, such as `?state=expired,tool-missing`. */
const states = new Set(search.get("state")?.split(","));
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
    {variant === "downloads" && <SceneSwitch scene={search.get("scene") ?? "busy"} />}
  </WindowFrame>
));

function Preview() {
  if (variant === "components") return <Gallery />;
  const found = channelFixtures[variant]?.();
  if (states.has("automation")) void found?.channels.setAutomation(true);
  const fixture = found && slow(found, delay);
  // JSX reads a prop each time, so a fixture made inline would differ between reads.
  // Such as `?variant=downloads&scene=failure#downloads`.
  const work = variant === "downloads" ? workFixture(search.get("scene")) : undefined;
  const downloads = slow(
    work?.downloads ??
      downloadsFixture({
        blocked: states.has("blocked"),
        modelsFail: states.has("models-fail"),
        gpuLost: states.has("gpu-lost"),
      }),
    delay,
  );
  const ytDlpSource = slow(
    ytDlpFixture(
      states.has("tool-missing")
        ? "missing"
        : states.has("tool-failed")
          ? "failed"
          : states.has("tool-bundled")
            ? "bundled"
            : "updated",
    ),
    delay,
  );
  const account = slow(
    accountFixture(
      states.has("expired")
        ? { status: "expired", source: "profile" }
        : states.has("signed-in")
          ? { status: "signedIn", source: "profile" }
          : undefined,
      states.has("account-fails"),
    ),
    delay,
  );
  const live = slow(
    work?.live ??
      liveFixture(
        states.has("trash-none")
          ? "none"
          : states.has("trash-many")
            ? "many"
            : states.has("trash-fails")
              ? "fails"
              : "some",
      ),
    delay,
  );
  const library = slow({ ...libraryFixtures.library(), ...work?.library }, delay);
  const organize = slow(
    work?.organize ??
      organizeFixture(
        variant === "records-long" ? "long" : variant === "records-empty" ? "empty" : "some",
      ),
    delay,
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
          library={library}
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
  const onboarding = onboardingFixtures[variant]?.();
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
            library={library}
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
  const listed = libraryFixtures[variant]?.();
  if (listed || variant.startsWith("playlist")) {
    const loading = variant.endsWith("-loading");
    const empty = variant.endsWith("-empty");
    const lists = organizeFixture(empty ? "empty" : "some");
    if (loading) lists.collections = () => new Promise(() => {});
    const source =
      listed ??
      libraryFixtures[loading ? "library-loading" : empty ? "library-empty" : "library"]();
    const app = channelFixtures.channels();
    if (!location.hash)
      location.hash = variant.startsWith("playlists")
        ? "playlists"
        : variant.startsWith("playlist")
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
  const imports = importFixtures[variant]?.();
  if (imports) return <ImportScreen source={imports} />;
  return <ChannelScreen source={channels[variant]} />;
}
