import { createSignal, For, Show } from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { Popover, PopoverItem } from "../../ui/components/popover";
import {
  CandidateActions,
  CandidateItems,
  candidateLabel,
  CandidateText,
  createCandidates,
} from "../setlists/setlist-sources";
import { sameChoice, type Playback, type Setlists } from "../setlists/setlists";
import { sourceLabel, type Transcript } from "../transcripts/transcripts";

type Page = "root" | "setlist" | "script";

/** Where the songs and the rows come from, one page each, and the checks that refresh them. */
export function Sources(props: {
  setlists: Setlists;
  transcript: Transcript;
  playback: Playback;
  /** The page plays saved media, which Fermata transcribes. */
  canGenerate: boolean;
  generating: boolean;
  onGenerate: () => void;
  /** Starts a new list. */
  onWrite: () => void;
  anchor?: Element;
}) {
  const candidates = createCandidates(props.setlists);
  const [page, setPage] = createSignal<Page>("root");
  const options = () => props.transcript.view()?.sources ?? [];
  const hasSetlist = () => props.setlists.view() !== undefined;
  const hasScript = () => options().length > 0 || props.canGenerate;
  /** With one section, the popover opens on it. */
  const shown = (): Page => {
    if (!hasSetlist()) return "script";
    if (!hasScript()) return "setlist";
    return page();
  };
  const usedLabel = () => {
    const used = candidates
      .candidates()
      .find((candidate) => sameChoice(candidate.choice, props.setlists.view()?.shown));
    return used && candidateLabel(used);
  };
  const scriptLabel = () => {
    const shown = options().find((option) => option.key === props.transcript.view()?.shown);
    return shown && sourceLabel(shown);
  };
  const title = () => {
    const opened = candidates.opened();
    if (shown() === "setlist" && opened) return candidateLabel(opened);
    return { root: "출처", setlist: "세트리스트", script: "스크립트" }[shown()];
  };
  const back = () => {
    if (shown() === "setlist" && candidates.opened()) return () => candidates.close();
    if (shown() !== "root" && hasSetlist() && hasScript()) return () => setPage("root");
    return undefined;
  };

  return (
    <Show when={hasSetlist() || hasScript()}>
      <Popover
        title={title()}
        onBack={back()}
        onOpenChange={(open) => {
          if (!open) return;
          setPage("root");
          candidates.close();
        }}
        side="top"
        align="end"
        anchor={props.anchor}
        action={
          <Show
            when={shown() === "setlist" && candidates.opened()}
            fallback={
              <>
                <Show when={shown() === "setlist"}>
                  <IconButton
                    icon={props.setlists.refreshing() ? "loading" : "refresh"}
                    label="세트리스트 새로고침"
                    size="sm"
                    disabled={props.setlists.refreshing()}
                    onClick={() => void props.setlists.refresh()}
                  />
                </Show>
                <Show
                  when={
                    shown() === "script" &&
                    props.canGenerate &&
                    (props.transcript.view()?.generated || options().length > 0)
                  }
                >
                  <IconButton
                    icon={props.generating ? "loading" : "refresh"}
                    label={
                      props.transcript.view()?.generated ? "스크립트 다시 생성" : "스크립트 생성"
                    }
                    size="sm"
                    disabled={props.generating}
                    onClick={() => props.onGenerate()}
                  />
                </Show>
              </>
            }
          >
            {(candidate) => (
              <CandidateActions
                setlists={props.setlists}
                candidates={candidates}
                candidate={candidate()}
              />
            )}
          </Show>
        }
        trigger={(trigger) => (
          <Button {...trigger} variant="glass" size="lg" icon="fileText">
            출처
          </Button>
        )}
      >
        <Show when={shown() === "root"}>
          <PopoverItem
            icon="music"
            label="세트리스트"
            value={usedLabel()}
            onSelect={() => setPage("setlist")}
          />
          <PopoverItem
            icon="captions"
            label="스크립트"
            value={scriptLabel()}
            onSelect={() => setPage("script")}
          />
        </Show>
        <Show when={shown() === "setlist"}>
          <Show
            when={candidates.opened()}
            fallback={<CandidateItems candidates={candidates} onWrite={props.onWrite} />}
          >
            {(candidate) => <CandidateText candidate={candidate()} playback={props.playback} />}
          </Show>
        </Show>
        <Show when={shown() === "script"}>
          <Show
            when={options().length > 0}
            fallback={
              <PopoverItem
                icon={props.generating ? "loading" : "captions"}
                label="스크립트 생성"
                last
                // A run on its way shows its progress here and is not asked for twice.
                onSelect={() => {
                  if (!props.generating) props.onGenerate();
                }}
              />
            }
          >
            <For each={options()} keyed={(found) => found.key}>
              {(found) => (
                <PopoverItem
                  label={sourceLabel(found())}
                  checked={found().key === props.transcript.view()?.shown}
                  last
                  onSelect={() => props.transcript.choose(found().key)}
                />
              )}
            </For>
          </Show>
        </Show>
      </Popover>
    </Show>
  );
}
