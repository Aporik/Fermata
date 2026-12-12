import { createSignal, For } from "solid-js";
import { Button } from "../../ui/components/button";
import { NameForm } from "../../ui/components/name-form";
import { Popover, PopoverCheck, PopoverSeparator } from "../../ui/components/popover";
import type { Video } from "./fixtures";
import { setVideoList, tagsOf } from "./library";

/** Shows the tags of a video and edits them. A new tag is put on the video right away. */
export function TagsButton(props: { video: Video }) {
  // A tag that no video has any more stays in the list until it closes.
  const [seen, setSeen] = createSignal<string[]>([]);
  const all = () => [...new Set([...seen(), ...tagsOf(props.video.kind)])];
  const put = (tag: string, on: boolean) =>
    setVideoList(
      props.video.id,
      "tags",
      on ? [...props.video.tags, tag] : props.video.tags.filter((other) => other !== tag),
    );

  return (
    <Popover
      title="태그 편집"
      onOpenChange={(open) => open && setSeen(tagsOf(props.video.kind))}
      trigger={(trigger) => (
        <Button {...trigger} variant="ghost" size="sm" icon="tag">
          {props.video.tags.join(", ") || "태그 추가"}
        </Button>
      )}
    >
      <For each={all()}>
        {(tag) => (
          <PopoverCheck
            label={tag}
            checked={props.video.tags.includes(tag)}
            onChange={(on) => put(tag, on)}
          />
        )}
      </For>
      <PopoverSeparator />
      <NameForm
        label="새 태그"
        placeholder="새 태그"
        submitLabel="만들기"
        onSubmit={(tag) => put(tag, true)}
      />
    </Popover>
  );
}
