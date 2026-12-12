import { Radio, RadioGroup, RadioIndicator } from "@ui-sdk/solid/radio";
import { createSignal, For, Show } from "solid-js";
import { Button } from "../../ui/components/button";
import { CancelButton, Dialog } from "../../ui/components/dialog";
import { SearchField } from "../../ui/components/field";
import type { Trigger } from "../../ui/components/menu";
import styles from "./add-channel.module.css";
import { Who } from "./collaborators";
import { library, registerChannel } from "./library";
import { navigate } from "./route";

/** Looks a channel up first, because an address or a name can fit more than one. */
export function AddChannel(props: { trigger: Trigger }) {
  const [open, setOpen] = createSignal(false);
  const [query, setQuery] = createSignal("");
  const [lookedUp, setLookedUp] = createSignal(false);
  const [chosen, setChosen] = createSignal<string>();
  // The draft finds every channel that it knows and has not added, whatever the text says.
  const found = () => library.channels.filter((channel) => !channel.registered);

  async function lookUp() {
    await new Promise((resolve) => setTimeout(resolve, 600));
    setLookedUp(true);
  }

  return (
    <Dialog
      title="채널 추가"
      wide
      trigger={props.trigger}
      open={open()}
      onOpenChange={(next) => {
        setOpen(next);
        if (!next) return;
        setQuery("");
        setLookedUp(false);
        setChosen(undefined);
      }}
      actions={
        <>
          <CancelButton />
          <Button
            variant="primary"
            disabled={!chosen()}
            onClick={() => {
              const id = chosen()!;
              registerChannel(id);
              setOpen(false);
              navigate({ page: "channel", id, tab: "videos" });
            }}
          >
            등록
          </Button>
        </>
      }
    >
      <div class={styles.look}>
        <SearchField
          label="채널 주소나 이름"
          placeholder="채널 주소, @핸들, 이름"
          icon="youtube"
          value={query()}
          onInput={setQuery}
          onSubmit={() => query().trim() && void lookUp()}
        />
        <Button variant="outline" disabled={query().trim() === ""} onClick={lookUp}>
          {lookedUp() ? "다시 조회" : "조회하기"}
        </Button>
      </div>
      <Show when={lookedUp()}>
        <Show
          when={found().length > 0}
          fallback={<p class={styles.none}>새로 추가할 채널을 찾지 못했어요.</p>}
        >
          <RadioGroup
            class={styles.found}
            aria-label="찾은 채널"
            value={chosen() ?? null}
            onValueChange={(value) => value && setChosen(value as string)}
          >
            <For each={found()}>
              {(channel) => (
                <Radio class={styles.channel} value={channel.id}>
                  <span class={styles.dot}>
                    <RadioIndicator />
                  </span>
                  <Who channel={channel} />
                </Radio>
              )}
            </For>
          </RadioGroup>
        </Show>
      </Show>
    </Dialog>
  );
}
