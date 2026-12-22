import type { JSX } from "@solidjs/web";
import { Show, useContext } from "solid-js";
import type { ChannelId, SearchSort, Tab } from "../desktop/bindings";
import { TagMenu } from "../organize/tag-menu";
import { builtInTags } from "../organize/tags";
import { IconButton } from "../ui/components/button";
import { ChoiceMenu, Menu, MenuCheckbox, MenuGroup, MenuSeparator } from "../ui/components/menu";
import { ControlBar } from "../ui/layout/list-bar";
import { Videos } from "../videos/video-actions";
import type { Search } from "./search";

const byDate: { value: SearchSort; label: string }[] = [
  { value: "newest", label: "최신순" },
  { value: "oldest", label: "오래된순" },
];
const sorts: typeof byDate = [{ value: "relevance", label: "관련도순" }, ...byDate];

const kinds: { value: Tab; label: string }[] = [
  { value: "videos", label: "동영상" },
  { value: "live", label: "라이브" },
  { value: "shorts", label: "Shorts" },
];

/** What sorts and narrows one tab of results. */
export function SearchBar(props: {
  ref: (element: HTMLDivElement) => void;
  search: Search;
  onChange: (change: Partial<Search>) => void;
  /** Lines have no relevance. */
  dated?: boolean;
  /** Every channel of the Archive. */
  channels: { id: ChannelId; name: string }[];
  /** The ones with results. */
  found: ChannelId[];
  /** Shows what narrows videos only, with the person's own tags. */
  tags?: string[];
  end?: JSX.Element;
}) {
  const channels = () => {
    const found = props.channels.filter(
      ({ id }) => id === props.search.channel || props.found.includes(id),
    );
    return [
      { value: "", label: "모든 채널" },
      ...found
        .map(({ id, name }) => ({ value: id, label: name }))
        .sort((a, b) => a.label.localeCompare(b.label)),
    ];
  };
  const { hidden } = useContext(Videos);
  const saved = () => props.search.filter;
  const choose = (kind: Tab | undefined) =>
    // Shorts have no tags.
    props.onChange(kind === "shorts" ? { kind, tag: undefined } : { kind });
  return (
    <ControlBar ref={props.ref} end={props.end}>
      <ChoiceMenu
        value={props.dated && props.search.sort !== "oldest" ? "newest" : props.search.sort}
        options={props.dated ? byDate : sorts}
        onChange={(sort) => props.onChange({ sort })}
      />
      <Show when={props.search.channel || props.found.length > 1}>
        <ChoiceMenu
          value={props.search.channel ?? ""}
          options={channels()}
          onChange={(channel) => props.onChange({ channel: channel || undefined })}
        />
      </Show>
      <Show when={props.tags}>
        {(tags) => (
          <>
            <Menu
              trigger={(trigger) => (
                <IconButton
                  {...trigger}
                  icon="filter"
                  label="필터"
                  variant="float"
                  size="lg"
                  active={props.search.kind !== undefined || saved() !== "all"}
                />
              )}
            >
              <MenuGroup
                label="종류"
                onReset={props.search.kind === undefined ? undefined : () => choose(undefined)}
              >
                {kinds.map(({ value, label }) => (
                  <MenuCheckbox
                    label={label}
                    checked={props.search.kind === value}
                    onChange={(checked) => choose(checked ? value : undefined)}
                  />
                ))}
              </MenuGroup>
              <MenuSeparator />
              <MenuGroup
                label="보존"
                onReset={saved() === "all" ? undefined : () => props.onChange({ filter: "all" })}
              >
                <MenuCheckbox
                  label="다운로드"
                  checked={saved() === "saved"}
                  onChange={(checked) => props.onChange({ filter: checked ? "saved" : "all" })}
                />
                <MenuCheckbox
                  label="미다운로드"
                  checked={saved() === "metadataOnly"}
                  onChange={(checked) =>
                    props.onChange({ filter: checked ? "metadataOnly" : "all" })
                  }
                />
                <Show when={hidden.any() || saved() === "hidden"}>
                  <MenuCheckbox
                    label="숨긴 영상만"
                    checked={saved() === "hidden"}
                    onChange={(checked) => props.onChange({ filter: checked ? "hidden" : "all" })}
                  />
                </Show>
              </MenuGroup>
            </Menu>
            <Show when={props.search.kind !== "shorts"}>
              <TagMenu
                floating
                tags={[...builtInTags, ...tags()]}
                tag={props.search.tag}
                onChange={(tag) => props.onChange({ tag })}
              />
            </Show>
          </>
        )}
      </Show>
    </ControlBar>
  );
}
