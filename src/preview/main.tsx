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
import type { LibrarySource } from "../library/source";
import { LibraryScreen } from "../library/library-screen";
import { onboardingFixtures } from "../onboarding/fixture";
import { createOrganizer, Organize } from "../organize/organizer";
import { organizeFixture } from "../organize/fixture";
import { NewCollectionDialog } from "../organize/new-collection";
import { PlaylistScreen } from "../playlists/playlist-screen";
import { PlaylistsScreen } from "../playlists/playlists-screen";
import { transcriptFixture } from "../player/transcripts/fixture";
import { chatFixture } from "../player/chat/fixture";
import { translationFixture } from "../player/translation/fixture";
import { ytDlpFixture } from "../settings/fixture";
import { FirstRun } from "../onboarding/first-run";
import { ChannelScreen } from "../ui/channel-screen";
import type { ChannelSource } from "../ui/channel-source";
import { ConfirmDialog } from "../ui/components/dialog";
import { ToastHost } from "../ui/components/toast";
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

/** The followed playlists of a library, or one of them. */
const playlistFixtures: Record<string, { source: LibrarySource; id?: string }> = {
  playlists: { source: libraryFixtures.library() },
  "playlists-empty": { source: libraryFixtures["library-empty"]() },
  "playlists-loading": { source: libraryFixtures["library-loading"]() },
  playlist: { source: libraryFixtures.library(), id: "pl-winter" },
  "playlist-loading": { source: libraryFixtures["library-loading"](), id: "pl-winter" },
  "playlist-missing": { source: libraryFixtures.library(), id: "missing" },
};

const search = new URLSearchParams(location.search);
const variant = search.get("variant");
const theme = search.get("theme");
if (theme === "light" || theme === "dark") document.documentElement.style.colorScheme = theme;

mount(() => {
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
  if (onboarding)
    return (
      <>
        <FirstRun source={onboarding}>
          <ChannelsApp
            {...channelFixtures.channels()}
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
  const library = variant ? libraryFixtures[variant]?.() : undefined;
  const lists = variant ? playlistFixtures[variant] : undefined;
  if (library || lists) {
    const organizer = createOrganizer({ source: () => organize });
    void organizer.load();
    const source = library ?? lists!.source;
    return (
      <Organize value={organizer}>
        {library ? (
          <LibraryScreen source={source} />
        ) : lists!.id ? (
          <PlaylistScreen library={source} id={lists!.id} />
        ) : (
          <PlaylistsScreen organizer={organizer} library={source} />
        )}
        <NewCollectionDialog organizer={organizer} />
        <ConfirmDialog />
        <ToastHost />
      </Organize>
    );
  }
  const imports = variant ? importFixtures[variant]?.() : undefined;
  if (imports) return <ImportScreen source={imports} />;
  if (variant) return <ChannelScreen source={channels[variant]} />;
  return <Drafts />;
});
