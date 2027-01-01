import { Show } from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { Popover } from "../../ui/components/popover";
import {
  CandidateActions,
  CandidateItems,
  candidateLabel,
  CandidateText,
  createCandidates,
} from "../setlists/setlist-sources";
import type { Playback, Setlists } from "../setlists/setlists";

/** Where the songs come from, and the check that refreshes it. */
export function Sources(props: {
  setlists: Setlists;
  playback: Playback;
  /** Starts a new list. */
  onWrite: () => void;
  anchor?: Element;
}) {
  const candidates = createCandidates(props.setlists);
  const title = () => {
    const opened = candidates.opened();
    return opened ? candidateLabel(opened) : "세트리스트";
  };

  return (
    <Show when={props.setlists.view()}>
      <Popover
        title={title()}
        onBack={candidates.opened() && (() => candidates.close())}
        onOpenChange={(open) => {
          if (open) candidates.close();
        }}
        side="top"
        align="end"
        anchor={props.anchor}
        action={
          <Show
            when={candidates.opened()}
            fallback={
              <IconButton
                icon={props.setlists.refreshing() ? "loading" : "refresh"}
                label="세트리스트 새로고침"
                size="sm"
                disabled={props.setlists.refreshing()}
                onClick={() => void props.setlists.refresh()}
              />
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
        <Show
          when={candidates.opened()}
          fallback={<CandidateItems candidates={candidates} onWrite={props.onWrite} />}
        >
          {(candidate) => <CandidateText candidate={candidate()} playback={props.playback} />}
        </Show>
      </Popover>
    </Show>
  );
}
