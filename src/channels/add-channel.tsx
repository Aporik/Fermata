import { createEffect, createMemo, createSignal, onSettled, Show } from "solid-js";
import type { ChannelId, ChannelLookupDto, ChannelSummary } from "../desktop/bindings";
import { nothing, plansFor, takesNew, takesPast } from "../downloads/collect";
import { CollectTable } from "../downloads/collect-table";
import { createPlaylistChoices } from "../downloads/playlist-choices";
import { itemKinds, type ItemKind, type PlansSource } from "../downloads/plans";
import { Alert } from "../ui/components/alert";
import { Avatar } from "../ui/components/avatar";
import { Button } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { Field } from "../ui/components/field";
import { Progress } from "../ui/components/progress";
import { Segmented } from "../ui/components/segmented";
import { toLink, type ChannelsSource, type Scan } from "./source";
import { YoutubeLookup } from "./youtube-lookup";
import styles from "./channels-app.module.css";

/**
 * Adds a channel in two steps. The first finds and registers it, which starts its first scan. The
 * second chooses what to save, while that scan lists what the channel already has.
 */
export function createAddChannel(options: {
  source: () => ChannelsSource;
  plans: () => PlansSource;
  scan: (id: ChannelId) => Scan | undefined;
}) {
  const [mode, setMode] = createSignal<"youtube" | "local">("youtube");
  const [name, setName] = createSignal("");
  const [found, setFound] = createSignal<ChannelLookupDto>();
  const [channel, setChannel] = createSignal<ChannelSummary>();
  const [collecting, setCollecting] = createSignal(nothing());
  const [busy, setBusy] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();
  const [rescanProblem, setRescanProblem] = createSignal<string>();
  const scan = () => {
    const added = channel();
    return added && options.scan(added.id);
  };
  /** The first scan still lists what the channel has. It may not have reported yet. */
  const scanning = () => scan()?.active ?? true;

  function pick(result: ChannelLookupDto | undefined) {
    setFound(result);
    // One that is kept goes on under the name that the person knows it by.
    setName(result?.owner?.name ?? result?.name ?? "");
    setProblem(undefined);
  }

  async function attempt<T>(run: () => Promise<T>) {
    setBusy(true);
    setProblem(undefined);
    try {
      return await run();
    } catch (error) {
      setProblem(String(error));
      return undefined;
    } finally {
      setBusy(false);
    }
  }
  return {
    source: options.source,
    plans: options.plans,
    mode,
    name,
    setName,
    found,
    channel,
    collecting,
    setCollecting,
    busy,
    problem,
    scan,
    scanning,
    setMode(next: "youtube" | "local") {
      if (busy()) return;
      setMode(next);
      pick(undefined);
    },
    pick,
    /** The name can be given, since what it names is known. */
    named: () => mode() === "local" || !!found(),
    canRegister: () => (mode() === "local" || !!found()) && !!name().trim() && !busy(),
    /** Resolves to the channel. One with a YouTube source goes on to the second step. */
    register: () =>
      attempt(async () => {
        const picked = found();
        const added = await options
          .source()
          .register(name().trim(), picked ? toLink(picked) : null);
        if (added.sources.length) setChannel(added);
        return added;
      }),
    /** Why the first scan could not list everything, or start again. */
    scanProblem: () => rescanProblem() ?? scan()?.error ?? undefined,
    /** Lists the channel again after its first scan failed. */
    async rescan() {
      const added = channel();
      if (!added) return;
      setRescanProblem(undefined);
      try {
        await options.source().refresh(added.id, true);
      } catch (error) {
        setRescanProblem(String(error));
      }
    },
    // A batch takes what is listed when it starts, so it waits for the scan.
    canFinish: () => !busy() && !(scanning() && takesPast(collecting())),
    /** Saves the choices as the channel's rules and batches. Resolves to whether it did. */
    finish: async (id: ChannelId) => {
      const { rules, batches } = plansFor(collecting());
      const plans = options.plans();
      const done = await attempt(async () => {
        await plans.setRules(id, rules);
        if (batches.length) await plans.startBatches(id, batches);
        return true;
      });
      return !!done;
    },
  };
}

export type AddChannel = ReturnType<typeof createAddChannel>;

/** The first step: a YouTube channel to find, or the name of a local one. */
export function FindChannel(props: {
  setup: AddChannel;
  onVisit: (id: ChannelId) => void;
  onSubmit: () => void;
}) {
  return (
    <div class={styles.form}>
      <Segmented
        label="채널 유형"
        value={props.setup.mode()}
        options={[
          { value: "youtube", label: "YouTube 채널" },
          { value: "local", label: "로컬 채널" },
        ]}
        onChange={(value) => props.setup.setMode(value)}
      />
      <Show when={props.setup.mode() === "youtube"}>
        <YoutubeLookup
          source={props.setup.source()}
          disabled={props.setup.busy()}
          onResult={(result) => props.setup.pick(result)}
          onVisit={(id) => props.onVisit(id)}
        />
      </Show>
      <Show when={props.setup.named()}>
        <Field
          label="이름"
          value={props.setup.name()}
          disabled={props.setup.busy()}
          onValueChange={(value: string) => props.setup.setName(value)}
          onKeyDown={(event: KeyboardEvent) => {
            if (event.key === "Enter" && !event.isComposing) props.onSubmit();
          }}
        />
      </Show>
      <Show when={props.setup.problem()}>
        {(message) => (
          <Alert tone="danger" title="채널을 추가하지 못했어요">
            <ErrorText error={message()} />
          </Alert>
        )}
      </Show>
    </div>
  );
}

/** The second step: what to save of the channel that was just added. */
export function ChooseCollecting(props: {
  setup: AddChannel;
  channel: ChannelSummary;
  automation: boolean;
  onAutomation: () => void;
}) {
  const [counts, setCounts] = createSignal<Partial<Record<ItemKind, number>>>({});
  const playlists = createPlaylistChoices({
    source: () => props.setup.plans(),
    linked: () => props.channel.sources,
  });
  const pages = createMemo(() => props.setup.scan()?.pages);
  const scanning = createMemo(() => props.setup.scanning());
  let counting = false;
  let again = false;
  let disposed = false;
  onSettled(() => () => {
    disposed = true;
  });
  /** Counts every kind, and once more if something was listed meanwhile. */
  async function recount(id: ChannelId, plans: PlansSource) {
    again = true;
    if (counting) return;
    counting = true;
    while (again && !disposed) {
      again = false;
      for (const kind of itemKinds) {
        try {
          const { matched } = await plans.preview(id, { sources: null, kinds: [kind], words: [] });
          if (!disposed) setCounts((known) => ({ ...known, [kind]: matched }));
        } catch {
          // The count only helps to choose. Saving reports what fails.
        }
      }
    }
    counting = false;
  }
  createEffect(
    () => ({
      id: props.channel.id,
      plans: props.setup.plans(),
      pages: pages(),
      scanning: scanning(),
    }),
    ({ id, plans }) => void recount(id, plans),
  );
  const count = (kind: ItemKind) => {
    const known = counts()[kind];
    const failed = !!props.setup.scan()?.error;
    // Nothing listed yet does not mean that the channel has none.
    if (known === undefined || (!known && (scanning() || failed))) return undefined;
    if (scanning()) return `${known}개…`;
    return failed ? `${known}개 이상` : `${known}개`;
  };
  return (
    <div class={styles.form}>
      <div class={styles.added}>
        <Avatar
          name={props.channel.name}
          image={props.setup.found()?.avatarDataUrl ?? undefined}
          size="lg"
        />
        <div>
          <strong>{props.channel.name}</strong>
          <p>{props.setup.found()?.handle}</p>
        </div>
      </div>
      <Show
        when={scanning()}
        fallback={
          <Show when={props.setup.scanProblem()}>
            {(message) => (
              <Alert
                tone="warning"
                title="목록을 끝까지 확인하지 못했어요"
                action={
                  <Button icon="refresh" onClick={() => void props.setup.rescan()}>
                    다시 시도
                  </Button>
                }
              >
                <ErrorText error={message()} />
              </Alert>
            )}
          </Show>
        }
      >
        <Progress label="목록 확인 중" value={null} labelled />
      </Show>
      <CollectTable
        value={props.setup.collecting()}
        playlists={playlists}
        count={count}
        disabled={props.setup.busy()}
        onChange={(value) => props.setup.setCollecting(value)}
      />
      <Show when={!props.automation && takesNew(props.setup.collecting())}>
        <Alert
          tone="info"
          title="자동 갱신이 꺼져 있어요"
          action={<Button onClick={() => props.onAutomation()}>자동 갱신 켜기</Button>}
        />
      </Show>
      <Show when={props.setup.problem()}>
        {(message) => (
          <Alert tone="danger" title="저장하지 못했어요">
            <ErrorText error={message()} />
          </Alert>
        )}
      </Show>
    </div>
  );
}
