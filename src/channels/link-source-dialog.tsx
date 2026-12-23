import { createSignal, Show } from "solid-js";
import type { ChannelId, ChannelLookupDto } from "../desktop/bindings";
import { Dialog, CancelButton } from "../ui/components/dialog";
import { Button } from "../ui/components/button";
import { Alert } from "../ui/components/alert";
import { YoutubeLookup } from "./youtube-lookup";
import { toLink, type ChannelsSource } from "./source";
import { ErrorText } from "../ui/components/error-text";
import styles from "./channels-app.module.css";

export function LinkSourceDialog(props: {
  source: ChannelsSource;
  id: ChannelId;
  onClose: () => void;
  onVisit: (id: ChannelId) => void;
}) {
  const [resolved, setResolved] = createSignal<ChannelLookupDto>();
  const [busy, setBusy] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();
  async function link() {
    const result = resolved();
    if (!result || busy()) return;
    setBusy(true);
    try {
      await props.source.linkSource(props.id, toLink(result));
      props.onVisit(props.id);
    } catch (error) {
      setProblem(String(error));
      setBusy(false);
    }
  }
  return (
    <Dialog
      open
      title="YouTube 채널 연결"
      onOpenChange={(open) => {
        if (!open && !busy()) props.onClose();
      }}
      actions={
        <>
          <CancelButton />
          <Button variant="primary" disabled={!resolved() || busy()} onClick={() => void link()}>
            연결
          </Button>
        </>
      }
    >
      <div class={styles.form}>
        <YoutubeLookup
          source={props.source}
          current={props.id}
          disabled={busy()}
          onResult={(value) => {
            setResolved(value);
            setProblem(undefined);
          }}
          onVisit={props.onVisit}
        />
        <Show when={problem()}>
          {(message) => (
            <Alert tone="danger" title="채널을 연결하지 못했어요">
              <ErrorText error={message()} />
            </Alert>
          )}
        </Show>
      </div>
    </Dialog>
  );
}
