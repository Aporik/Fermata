import { Show } from "solid-js";
import type { ChannelId } from "../desktop/bindings";
import type { PlansSource } from "../downloads/plans";
import { Button } from "../ui/components/button";
import { CancelButton, Dialog } from "../ui/components/dialog";
import { ChooseCollecting, createAddChannel, FindChannel } from "./add-channel";
import type { ChannelsSource, Scan } from "./source";

export function RegisterChannelDialog(props: {
  source: ChannelsSource;
  plans: PlansSource;
  scans: Record<ChannelId, Scan>;
  automation: boolean;
  onAutomation: () => void;
  onClose: () => void;
  onVisit: (id: ChannelId) => void;
}) {
  const setup = createAddChannel({
    source: () => props.source,
    plans: () => props.plans,
    scan: (id) => props.scans[id],
  });
  async function register() {
    if (!setup.canRegister()) return;
    const added = await setup.register();
    if (added && !added.sources.length) props.onVisit(added.id);
  }
  async function finish(id: ChannelId) {
    if (setup.canFinish() && (await setup.finish(id))) props.onVisit(id);
  }
  return (
    <Dialog
      open
      wide
      title="채널 추가"
      onOpenChange={(open) => {
        if (open || setup.busy()) return;
        // The channel is registered by the second step, so leaving it shows the channel.
        const added = setup.channel();
        if (added) props.onVisit(added.id);
        else props.onClose();
      }}
      actions={
        <Show
          when={setup.channel()}
          fallback={
            <>
              <CancelButton />
              <Button
                variant="primary"
                disabled={!setup.canRegister()}
                onClick={() => void register()}
              >
                추가
              </Button>
            </>
          }
        >
          {(channel) => (
            <>
              <Button
                variant="outline"
                disabled={setup.busy()}
                onClick={() => props.onVisit(channel().id)}
              >
                나중에
              </Button>
              <Button
                variant="primary"
                disabled={!setup.canFinish()}
                onClick={() => void finish(channel().id)}
              >
                저장
              </Button>
            </>
          )}
        </Show>
      }
    >
      <Show
        when={setup.channel()}
        fallback={
          <FindChannel
            setup={setup}
            onVisit={(id) => props.onVisit(id)}
            onSubmit={() => void register()}
          />
        }
      >
        {(channel) => (
          <ChooseCollecting
            setup={setup}
            channel={channel()}
            automation={props.automation}
            onAutomation={() => props.onAutomation()}
          />
        )}
      </Show>
    </Dialog>
  );
}
