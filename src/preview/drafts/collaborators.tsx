import { createSignal, For, Show } from "solid-js";
import { Avatar } from "../../ui/components/avatar";
import { Button, IconButton } from "../../ui/components/button";
import { CancelButton, Dialog } from "../../ui/components/dialog";
import { SearchField } from "../../ui/components/field";
import { Icon } from "../../ui/components/icon";
import styles from "./collaborators.module.css";
import type { Channel, Video } from "./fixtures";
import { findChannel, findVideo, library, setVideoList } from "./library";

const [editedId, setEditedId] = createSignal<string>();

/** Opens `CollaboratorsDialog` for a video. */
export const editCollaborators = (videoId: string) => setEditedId(videoId);

/** Place one near the app's root. */
export function CollaboratorsDialog() {
  return (
    <Show when={editedId()} keyed>
      {(id) => <Editor video={findVideo(id)} />}
    </Show>
  );
}

function Editor(props: { video: Video }) {
  const [chosen, setChosen] = createSignal(() => [...props.video.collaborators]);
  const [query, setQuery] = createSignal("");
  const others = () =>
    library.channels.filter(
      (channel) =>
        channel.id !== props.video.channelId &&
        `${channel.name} ${channel.handle}`.toLowerCase().includes(query().trim().toLowerCase()),
    );
  const changed = () =>
    [...chosen()].sort().join() !== [...props.video.collaborators].sort().join();
  const toggle = (id: string) =>
    setChosen(chosen().includes(id) ? chosen().filter((other) => other !== id) : [...chosen(), id]);

  return (
    <Dialog
      title="공동작업자 편집"
      open
      onOpenChange={(open) => !open && setEditedId(undefined)}
      actions={
        <>
          <CancelButton />
          <Button
            variant="primary"
            disabled={!changed()}
            onClick={() => {
              setVideoList(props.video.id, "collaborators", chosen());
              setEditedId(undefined);
            }}
          >
            저장
          </Button>
        </>
      }
    >
      <div class={styles.editor}>
        <div class={styles.uploader}>
          <Who channel={findChannel(props.video.channelId)} />
          <span class={styles.role}>업로더</span>
        </div>
        <Show when={chosen().length > 0}>
          <ul class={styles.chips} aria-label="공동작업자">
            <For each={chosen()}>
              {(id) => (
                <li class={styles.chip}>
                  <Avatar name={findChannel(id).name} image={findChannel(id).image} size="xs" />
                  {findChannel(id).name}
                  <IconButton
                    icon="close"
                    label={`${findChannel(id).name} 빼기`}
                    size="xs"
                    onClick={() => toggle(id)}
                  />
                </li>
              )}
            </For>
          </ul>
        </Show>
        <SearchField label="알려진 채널 검색" value={query()} onInput={setQuery} />
        <div class={styles.list}>
          <For each={others()} fallback={<p class={styles.none}>맞는 채널이 없어요.</p>}>
            {(channel) => (
              <button
                type="button"
                role="checkbox"
                aria-checked={chosen().includes(channel.id) ? "true" : "false"}
                class={styles.channel}
                onClick={() => toggle(channel.id)}
              >
                <Who channel={channel} />
                <Show when={chosen().includes(channel.id)}>
                  <Icon name="check" />
                </Show>
              </button>
            )}
          </For>
        </div>
      </div>
    </Dialog>
  );
}

/** A channel with its handle, on two lines. */
export function Who(props: { channel: Channel }) {
  return (
    <>
      <Avatar name={props.channel.name} image={props.channel.image} size="md" />
      <span class={styles.who}>
        <span class={styles.name}>{props.channel.name}</span>
        <span class={styles.handle}>{props.channel.handle}</span>
      </span>
    </>
  );
}
