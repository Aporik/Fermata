import {
  createEffect,
  createMemo,
  createSignal,
  flush,
  For,
  onSettled,
  Show,
  untrack,
  useContext,
} from "solid-js";
import { ChannelAvatar } from "../channels/channel-avatar";
import { channelHref } from "../channels/route";
import type { ChannelsSource } from "../channels/source";
import type { ItemId, Playable } from "../desktop/bindings";
import { SaveToCollection } from "../organize/new-collection";
import { fail, useOrganizer } from "../organize/organizer";
import { Collaborators } from "../player/collaborators";
import { LinkedText } from "../player/linked-text";
import { playbackOf } from "../player/playback";
import type { PlayerControls } from "../player/player";
import { playHref } from "../player/playlist/playlist";
import { Button, IconButton } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { Menu, MenuItem } from "../ui/components/menu";
import skeleton from "../ui/components/skeleton.module.css";
import { isNotch } from "../ui/smooth-wheel";
import { createFullscreenToggle } from "../ui/layout/fullscreen";
import { Panel } from "../ui/layout/panel";
import { PublishedDate } from "../videos/published-date";
import { playableVideo, Videos } from "../videos/video-actions";
import { VideoMenuItems } from "../videos/video-menu";
import { channelShorts, shortHref } from "./channel-shorts";
import { openedWith, startingAt, type Short } from "./feed";
import { PlayingShort } from "./playing-short";
import styles from "./shorts-screen.module.css";

/** How many places around the one that plays hold a picture. */
const NEAR = 2;
/** A glide without a scroll event for this long has stopped. */
const REST_MS = 200;

/** A popover that opens over the feed scrolls and selects by itself. */
const inPopover = (event: Event) =>
  event.target instanceof Element && event.target.closest("[popover]") !== null;

/** A press leaves no focus behind, or Space would press the button again in place of playing. */
function keepFocus(event: MouseEvent) {
  if (!inPopover(event)) event.preventDefault();
}

/** Shorts one below another. The one in view plays, and Up, Down and the wheel go on. */
export function ShortsScreen(props: { item: ItemId; channels: ChannelsSource }) {
  const source = untrack(() => props.channels.player);
  const organizer = useOrganizer();
  const { hidden, deletion } = useContext(Videos);
  const first = untrack(() => props.item);
  const known = openedWith(first);
  const [feed, setFeed] = createSignal<Short[]>(
    known ?? [{ item: first, title: "", image: undefined }],
  );
  const [current, setCurrent] = createSignal(first);
  const index = createMemo(() => feed().findIndex((short) => short.item === current()));
  /** The last read. It is about another Short until the one in view is read. */
  const [read, setRead] = createSignal<{ item: ItemId; playable?: Playable; failed?: string }>();
  /** The last Short whose player reported that it cannot play. */
  const [broken, setBroken] = createSignal<ItemId>();
  const [info, setInfo] = createSignal(false);
  const playing = createMemo(() => {
    const found = read();
    return found?.item === current() && found.playable
      ? { item: found.item, playable: found.playable }
      : undefined;
  });
  const failed = () => (read()?.item === current() ? read()?.failed : undefined);
  const playback = createMemo(() => {
    const found = playing();
    return found && playbackOf({ ...found, source, online: false });
  });
  const playsHere = createMemo(() => {
    const found = playback();
    return found && found.on !== "outside" && broken() !== current() ? found : undefined;
  });

  /** Nothing covers YouTube's own player, so the title and the channel show beside it instead. */
  const bare = () => playsHere()?.on === "remote";

  let screen: HTMLElement | undefined;
  let scroller: HTMLElement | undefined;
  let controls: PlayerControls | undefined;
  /** A step scrolls to `current`, whose way there passes others. */
  let gliding = false;
  let rest: ReturnType<typeof setTimeout> | undefined;
  /** The height of the feed when it was last aligned. */
  let aligned = 0;

  const place = () => (scroller ? scroller.scrollHeight / feed().length : 0);

  function show(item: ItemId) {
    // A link may have opened another entry meanwhile.
    if (item === current() || location.hash !== shortHref(current())) return;
    setCurrent(item);
    // Back from elsewhere returns to the Short last seen, and Back from here leaves the feed.
    history.replaceState(history.state, "", shortHref(item));
  }

  function step(by: -1 | 1) {
    const to = index() + by;
    const next = feed()[to];
    if (!next || !scroller) return;
    show(next.item);
    glide();
    const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
    scroller.scrollTo({ top: to * place(), behavior: still ? "instant" : "smooth" });
  }

  /** Holds until the scroll arrives, or rests somewhere else, as when the person takes it over. */
  function glide() {
    gliding = true;
    clearTimeout(rest);
    rest = setTimeout(() => {
      gliding = false;
      scrolled();
    }, REST_MS);
  }

  /** Puts the one in view back in its place, whose height changed. */
  function align() {
    gliding = false;
    if (!scroller) return;
    aligned = scroller.clientHeight;
    scroller.scrollTop = index() * place();
  }

  function scrolled() {
    if (!scroller || !place()) return;
    // Fullscreen lays the feed out anew, which can snap to another Short before the observer runs.
    if (scroller.clientHeight !== aligned) {
      align();
      return;
    }
    const at = scroller.scrollTop / place();
    if (gliding) {
      if (Math.abs(at - index()) * place() < 2) gliding = false;
      else glide();
      return;
    }
    const seen = feed()[Math.round(at)];
    if (seen) show(seen.item);
  }

  /** A notch is less than half a place, which snapping would undo. A touchpad scrolls by itself. */
  function turned(event: WheelEvent) {
    if (event.ctrlKey || event.shiftKey || !event.deltaY || inPopover(event)) return;
    if (!isNotch(event)) {
      gliding = false;
      return;
    }
    event.preventDefault();
    if (!gliding) step(event.deltaY < 0 ? -1 : 1);
  }

  createEffect(current, (item) => {
    let stale = false;
    setBroken(undefined);
    controls = undefined;
    source.playable(item).then(
      (playable) => {
        if (stale) return;
        // Left and returned to before the other was read, it plays already.
        if (!playing()) setRead({ item, playable });
        // The first read of a file checks it, which takes a moment, so the next one is ready.
        const next = feed()[index() + 1];
        if (next) void source.playable(next.item).catch(() => undefined);
        if (feed().length === 1 && !known) void fill(playable);
      },
      (error: unknown) => {
        if (!stale) setRead({ item, failed: String(error) });
      },
    );
    return () => {
      stale = true;
    };
  });

  // A deletion of what plays goes on online, and its undo comes back to the file.
  createEffect(deletion.changed, (changed) => {
    const item = untrack(current);
    if (!changed?.has(item)) return;
    const show = (found: { playable?: Playable; failed?: string }) => {
      if (current() === item) setRead({ item, ...found });
    };
    source.playable(item).then(
      (playable) => show({ playable }),
      (error: unknown) => show({ failed: String(error) }),
    );
  });

  let disposed = false;
  /** Opened without a list, as after a restart, the feed goes through the channel's Shorts. */
  async function fill({ channel, title }: Playable) {
    if (!channel) return;
    const detail = await props.channels.get(channel.id).catch(() => undefined);
    if (!detail || disposed) return;
    const listed = detail.items.filter((item) => !hidden.has(item.id));
    const shorts = channelShorts(listed, (item) => props.channels.thumbnailUrl(item));
    setFeed(startingAt({ item: first, title, image: undefined }, shorts));
    flush();
    align();
  }

  function back() {
    const channel = playing()?.playable.channel;
    if (history.length > 1) history.back();
    else location.hash = channel ? channelHref(channel.id, "shorts") : "#home";
  }

  const changeFullscreen = createFullscreenToggle();
  function toggleFullscreen() {
    if (screen) void changeFullscreen(screen);
  }

  const keys: Record<string, () => void> = {
    ArrowUp: () => step(-1),
    PageUp: () => step(-1),
    ArrowDown: () => step(1),
    PageDown: () => step(1),
    // Also where nothing plays, which fullscreen can step onto.
    KeyF: toggleFullscreen,
  };

  onSettled(() => {
    align();
    const resized = new ResizeObserver(align);
    if (scroller) resized.observe(scroller);
    const press = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.ctrlKey || event.altKey || event.metaKey) return;
      if (!(event.target instanceof Element) || event.shiftKey) return;
      if (
        event.target.closest(
          "input, textarea, dialog, [role='dialog'], [role='menu'], [role='slider'], [popover]",
        )
      )
        return;
      const run = event.code === "Escape" && info() ? () => setInfo(false) : keys[event.code];
      if (!run) return;
      // The player would change the volume, and the feed scroll by its own step.
      event.preventDefault();
      // Held, it would fade the screen again and again.
      if (event.repeat && run === toggleFullscreen) return;
      run();
    };
    scroller?.addEventListener("wheel", turned, { passive: false });
    // Ahead of the player.
    addEventListener("keydown", press, { capture: true });
    return () => {
      disposed = true;
      resized.disconnect();
      clearTimeout(rest);
      removeEventListener("keydown", press, { capture: true });
    };
  });

  const People = (inner: { playable: Playable; size: "sm" | "md" }) => (
    <div class={styles.people}>
      <Show when={inner.playable.channel}>
        {(channel) => (
          <a href={channelHref(channel().id, "videos")} draggable="false">
            <ChannelAvatar channel={channel().id} name={channel().name} size={inner.size} />
            <span>{channel().name}</span>
          </a>
        )}
      </Show>
      <Collaborators source={source} item={current()} version={inner.playable.version} />
    </div>
  );

  const Title = (inner: { playable: Playable }) => (
    <div class={styles.title} onMouseDown={keepFocus}>
      <People playable={inner.playable} size="sm" />
      <button type="button" onClick={() => setInfo(true)}>
        {inner.playable.title}
      </button>
    </div>
  );

  return (
    <Panel fixed>
      <div
        ref={(element) => (screen = element)}
        class={styles.screen}
        data-info={info() ? "" : undefined}
      >
        <div class={styles.feed}>
          <div
            ref={(element) => (scroller = element)}
            class={styles.scroller}
            aria-label="Shorts"
            role="region"
            onScroll={scrolled}
          >
            <For each={feed()} keyed={(short) => short.item}>
              {(short, at) => (
                <div class={styles.place}>
                  <Show when={Math.abs(at() - index()) <= NEAR}>
                    <div class={styles.short}>
                      <div class={styles.frame}>
                        <Show when={short().image}>
                          {(image) => (
                            <img class={styles.picture} src={image()} alt="" draggable="false" />
                          )}
                        </Show>
                        <Show when={short().item === current()}>
                          <Show when={!short().image && !playing() && !failed()}>
                            <div
                              class={[styles.picture, skeleton.place]}
                              role="status"
                              aria-label="Shorts 불러오는 중"
                            />
                          </Show>
                          <Show when={playing()} keyed>
                            {(found) => (
                              <>
                                <Show
                                  when={playsHere()}
                                  fallback={
                                    <CannotPlay
                                      item={found.item}
                                      playable={found.playable}
                                      outside={playback()?.on === "outside"}
                                    />
                                  }
                                >
                                  {(plays) => (
                                    <PlayingShort
                                      item={found.item}
                                      playable={found.playable}
                                      playback={plays()}
                                      source={source}
                                      onControls={(made) => (controls = made)}
                                      onFullscreen={toggleFullscreen}
                                      onError={() => setBroken(found.item)}
                                    />
                                  )}
                                </Show>
                                <Show when={!bare()}>
                                  <Title playable={found.playable} />
                                </Show>
                              </>
                            )}
                          </Show>
                          <Show when={failed()}>
                            {(error) => (
                              <div class={styles.notice}>
                                <p>
                                  <ErrorText error={error()} />
                                </p>
                              </div>
                            )}
                          </Show>
                        </Show>
                      </div>
                      <div class={styles.actions} onMouseDown={keepFocus}>
                        <Show when={short().item === current() && playing()}>
                          {(found) => (
                            <>
                              <IconButton
                                icon="info"
                                label="설명"
                                variant="secondary"
                                size="lg"
                                active={info()}
                                onClick={() => setInfo((open) => !open)}
                              />
                              <SaveToCollection
                                organizer={organizer}
                                items={[found().item]}
                                trigger={(trigger) => (
                                  <IconButton
                                    {...trigger}
                                    icon="playlistAdd"
                                    label="재생목록에 저장"
                                    variant="secondary"
                                    size="lg"
                                  />
                                )}
                              />
                              <Menu
                                align="end"
                                trigger={(trigger) => (
                                  <IconButton
                                    {...trigger}
                                    icon="more"
                                    label="영상 메뉴"
                                    variant="secondary"
                                    size="lg"
                                  />
                                )}
                              >
                                <VideoMenuItems
                                  video={playableVideo(found().item, found().playable)}
                                  withoutPlaylists
                                  own={
                                    <MenuItem
                                      icon="panelRight"
                                      onSelect={() =>
                                        (location.hash = playHref({
                                          item: found().item,
                                          online: found().playable.version === null,
                                        }))
                                      }
                                    >
                                      시청 화면에서 열기
                                    </MenuItem>
                                  }
                                />
                              </Menu>
                            </>
                          )}
                        </Show>
                      </div>
                    </div>
                  </Show>
                </div>
              )}
            </For>
          </div>
          <div class={styles.back}>
            <IconButton
              icon="chevronLeft"
              label="뒤로"
              variant="secondary"
              size="lg"
              onClick={back}
            />
          </div>
          <div class={styles.steps} onMouseDown={keepFocus}>
            <IconButton
              icon="arrowUp"
              label="이전 Shorts"
              keys="↑"
              variant="secondary"
              size="lg"
              disabled={index() <= 0}
              onClick={() => step(-1)}
            />
            <IconButton
              icon="arrowDown"
              label="다음 Shorts"
              keys="↓"
              variant="secondary"
              size="lg"
              disabled={index() >= feed().length - 1}
              onClick={() => step(1)}
            />
          </div>
        </div>
        <Show when={info()}>
          <aside class={styles.info} aria-label="설명">
            <header>
              <h2>설명</h2>
              <IconButton icon="close" label="닫기" onClick={() => setInfo(false)} />
            </header>
            <Show when={playing()?.playable}>
              {(playable) => (
                <div class={styles.facts}>
                  <Show when={bare()}>
                    <h1>{playable().title}</h1>
                    <People playable={playable()} size="md" />
                  </Show>
                  <section>
                    <Show when={playable().published}>
                      {(published) => <PublishedDate published={published()} />}
                    </Show>
                    <Show when={playable().description}>
                      {(text) => (
                        <p>
                          <LinkedText
                            text={text()}
                            onOpen={(url) =>
                              void source
                                .openLink(url)
                                .catch((error) => fail(error, "링크를 열지 못했어요."))
                            }
                            onSeek={(seconds) => controls?.seek(seconds)}
                            still={!playsHere()}
                          />
                        </p>
                      )}
                    </Show>
                  </section>
                </div>
              )}
            </Show>
          </aside>
        </Show>
      </div>
    </Panel>
  );
}

/** Stands over the thumbnail of a Short the app does not play, with what still opens it. */
function CannotPlay(props: { item: ItemId; playable: Playable; outside: boolean }) {
  const videos = useContext(Videos);
  const open = () => void videos.open(props.item).catch((error) => fail(error, "열지 못했어요."));
  const browse = (video: string) =>
    void videos.browse(video).catch((error) => fail(error, "YouTube를 열지 못했어요."));
  return (
    <div class={styles.notice}>
      <p>이 영상을 재생할 수 없어요.</p>
      <Show
        when={props.outside}
        fallback={
          <Show when={props.playable.youtube}>
            {(video) => (
              <Button icon="youtube" onClick={() => browse(video())}>
                YouTube에서 열기
              </Button>
            )}
          </Show>
        }
      >
        <Button icon="play" onClick={open}>
          기본 플레이어로 열기
        </Button>
      </Show>
    </div>
  );
}
