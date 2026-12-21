import type { JSX } from "@solidjs/web";
import { createSignal, Errored, For, Loading, onSettled, Show } from "solid-js";
import { AccountControls, createAccount } from "../account/account-controls";
import type { AccountSource } from "../account/source";
import { ChooseCollecting, createAddChannel, FindChannel } from "../channels/add-channel";
import { createScans } from "../channels/scans";
import type { ChannelsSource } from "../channels/source";
import type { ChannelId } from "../desktop/bindings";
import type { PlansSource } from "../downloads/plans";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { Icon } from "../ui/components/icon";
import styles from "./setup.module.css";
import { Window } from "./window";

/** The first step is done once an Archive is open. */
const steps = ["아카이브", "YouTube 로그인", "첫 채널"];

/** What follows a new Archive: signing in to YouTube, then the first channel. Both may wait. */
export function Setup(props: {
  account: AccountSource;
  channels: ChannelsSource;
  plans: PlansSource;
  onDone: () => void;
}) {
  const [step, setStep] = createSignal<"account" | "channel">("account");
  function leave(id?: ChannelId) {
    if (id) location.hash = `channel/${id}`;
    props.onDone();
  }
  return (
    <Window>
      <div class={styles.setup}>
        <Steps current={step() === "account" ? 1 : 2} />
        <Show
          when={step() === "channel"}
          fallback={<AccountStep source={props.account} onNext={() => setStep("channel")} />}
        >
          <ChannelStep
            channels={props.channels}
            plans={props.plans}
            onBack={() => setStep("account")}
            onDone={leave}
          />
        </Show>
      </div>
    </Window>
  );
}

function Steps(props: { current: number }) {
  return (
    <ol class={styles.steps}>
      <For each={steps}>
        {(label, index) => (
          <li aria-current={index() === props.current ? "step" : undefined}>
            <span class={styles.number}>
              <Show when={index() < props.current} fallback={index() + 1}>
                <Icon name="check" size={12} />
              </Show>
            </span>
            {label}
          </li>
        )}
      </For>
    </ol>
  );
}

function Foot(props: { onBack?: () => void; children: JSX.Element }) {
  return (
    <div class={styles.foot}>
      <Show when={props.onBack}>
        {(back) => (
          <Button variant="ghost" icon="chevronLeft" onClick={() => back()()}>
            이전
          </Button>
        )}
      </Show>
      <div class={styles.next}>{props.children}</div>
    </div>
  );
}

function AccountStep(props: { source: AccountSource; onNext: () => void }) {
  const account = createAccount(() => props.source);
  const Later = () => (
    <Button variant="outline" onClick={() => props.onNext()}>
      나중에
    </Button>
  );
  return (
    <>
      <div>
        <h1 class={styles.title}>YouTube 로그인</h1>
        <AccountControls state={account} />
      </div>
      <Foot>
        {/* A status that cannot be read never keeps the person here. */}
        <Errored fallback={<Later />}>
          <Loading fallback={<Later />}>
            <Show when={account.signedIn()} fallback={<Later />}>
              <Button variant="primary" onClick={() => props.onNext()}>
                다음
              </Button>
            </Show>
          </Loading>
        </Errored>
      </Foot>
    </>
  );
}

function ChannelStep(props: {
  channels: ChannelsSource;
  plans: PlansSource;
  onBack: () => void;
  onDone: (id?: ChannelId) => void;
}) {
  let content: HTMLDivElement | undefined;
  const [automation, setAutomation] = createSignal(false);
  const [failure, setFailure] = createSignal<string>();
  const { scans, receive } = createScans();
  const setup = createAddChannel({
    source: () => props.channels,
    plans: () => props.plans,
    scan: (id) => scans()[id],
  });
  const fail = (error: unknown) => setFailure(String(error));
  onSettled(() => {
    let disposed = false;
    async function listen() {
      await props.channels.subscribeEvents((event) => {
        if (!disposed) receive(event);
      });
      const status = await props.channels.refreshStatus();
      if (!disposed) setAutomation(status.automation);
    }
    void listen().catch(fail);
    // A dialog does this itself, and a browser honors `autofocus` only once in a page.
    content?.querySelector<HTMLElement>("[autofocus]")?.focus();
    return () => {
      disposed = true;
    };
  });
  async function register() {
    if (!setup.canRegister()) return;
    const added = await setup.register();
    if (added && !added.sources.length) props.onDone(added.id);
  }
  async function finish(id: ChannelId) {
    if (setup.canFinish() && (await setup.finish(id))) props.onDone(id);
  }
  return (
    <>
      <div
        ref={(element) => {
          content = element;
        }}
      >
        <h1 class={styles.title}>첫 채널 추가</h1>
        <Show
          when={setup.channel()}
          fallback={
            <FindChannel
              setup={setup}
              onVisit={(id) => props.onDone(id)}
              onSubmit={() => void register()}
            />
          }
        >
          {(channel) => (
            <ChooseCollecting
              setup={setup}
              channel={channel()}
              automation={automation()}
              onAutomation={() =>
                void props.channels.setAutomation(!automation()).then(setAutomation).catch(fail)
              }
            />
          )}
        </Show>
      </div>
      <Show when={failure()}>
        {(message) => (
          <Alert tone="danger" title="요청을 처리하지 못했어요">
            <ErrorText error={message()} />
          </Alert>
        )}
      </Show>
      <Show
        when={setup.channel()}
        fallback={
          <Foot onBack={setup.busy() ? undefined : () => props.onBack()}>
            <Button variant="outline" disabled={setup.busy()} onClick={() => props.onDone()}>
              건너뛰기
            </Button>
            <Button
              variant="primary"
              disabled={!setup.canRegister()}
              onClick={() => void register()}
            >
              등록
            </Button>
          </Foot>
        }
      >
        {(channel) => (
          <Foot>
            <Button
              variant="outline"
              disabled={setup.busy()}
              onClick={() => props.onDone(channel().id)}
            >
              나중에
            </Button>
            <Button
              variant="primary"
              disabled={!setup.canFinish()}
              onClick={() => void finish(channel().id)}
            >
              완료
            </Button>
          </Foot>
        )}
      </Show>
    </>
  );
}
