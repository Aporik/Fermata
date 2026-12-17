import { createMemo, createSignal, Errored, For, Loading, refresh, Show } from "solid-js";
import type { CheckDto, PromotionDto, VersionDto } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Dialog } from "../ui/components/dialog";
import { StatusChip } from "../ui/components/status";
import { formatClock } from "../ui/format";
import {
  defect,
  origins,
  range,
  ranges,
  settleReasons,
  stages,
  uncertainReason,
  verdict,
  when,
} from "./describe";
import type { Live } from "./live";
import type { LiveSource } from "./source";
import styles from "./versions-dialog.module.css";

/** One live item's versions, its latest verdict, and whether it settled. */
export function VersionsDialog(props: { live: Live; source: LiveSource }) {
  const request = () => props.live.shown();
  const promotion = createMemo(() => {
    const id = request()?.item;
    return id ? props.source.promotion(id) : null;
  });
  const [busy, setBusy] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();
  async function settle(id: string) {
    setBusy(true);
    setProblem(undefined);
    try {
      await props.live.settle(id);
      void refresh(promotion);
    } catch (error) {
      setProblem(String(error));
    } finally {
      setBusy(false);
    }
  }
  function open(id: string, version: string) {
    setProblem(undefined);
    props.live.play(id, version).catch((error: unknown) => setProblem(String(error)));
  }
  const title = () => {
    const id = request()?.item;
    return (id && props.live.promotion(id)?.title) || "버전";
  };
  return (
    <Dialog
      open={props.live.open()}
      onOpenChange={(open) => {
        if (!open) props.live.hide();
      }}
      title={title()}
      wide
      focusContent
    >
      <div class={styles.content}>
        <Show when={problem()}>
          {(message) => (
            <Alert tone="danger" title="요청을 처리하지 못했어요">
              {message()}
            </Alert>
          )}
        </Show>
        <Errored
          fallback={(error, retry) => (
            <Alert
              tone="danger"
              title="버전을 불러오지 못했어요"
              action={<Button onClick={retry}>다시 시도</Button>}
            >
              {String(error())}
            </Alert>
          )}
        >
          <Loading on={request()} fallback={<p class={styles.note}>버전을 불러오는 중</p>}>
            <Show
              when={promotion()}
              fallback={<p class={styles.note}>이 항목에는 라이브 버전 기록이 없어요.</p>}
            >
              {(current) => (
                <Promotion
                  promotion={current()}
                  busy={busy()}
                  onSettle={() => void settle(current().item)}
                  onOpen={(version) => open(current().item, version)}
                />
              )}
            </Show>
          </Loading>
        </Errored>
      </div>
    </Dialog>
  );
}

function Promotion(props: {
  promotion: PromotionDto;
  busy: boolean;
  onSettle: () => void;
  onOpen: (version: string) => void;
}) {
  const latest = () => props.promotion.checks.at(-1);
  return (
    <>
      <Show
        when={props.promotion.settled}
        fallback={
          <section class={styles.state}>
            <div class={styles.line}>
              <StatusChip status="provisional" />
              <span class={styles.meta}>{waiting(props.promotion)}</span>
              <Button
                size="sm"
                icon="check"
                disabled={props.busy || props.promotion.applying}
                onClick={() => props.onSettle()}
              >
                지금 확정
              </Button>
            </div>
            <p class={styles.note}>
              확정하면 더 저장하거나 비교하지 않아요. 아직 비교하지 않은 버전은 그대로 둬요.
            </p>
          </section>
        }
      >
        {(settled) => (
          <section class={styles.state}>
            <div class={styles.line}>
              <StatusChip status="saved" label="확정됨" />
              <span class={styles.meta}>
                {settleReasons[settled().reason]} · {when(settled().at)}
              </span>
            </div>
          </section>
        )}
      </Show>
      <Show when={latest()}>
        {(check) => <Verdict promotion={props.promotion} check={check()} />}
      </Show>
      <section>
        <h3 class={styles.heading}>버전 {props.promotion.versions.length}개</h3>
        <ul class={styles.versions}>
          <For each={props.promotion.versions} keyed={(version) => version.id}>
            {(version) => (
              <VersionRow version={version()} onOpen={() => props.onOpen(version().id)} />
            )}
          </For>
        </ul>
      </section>
      <Show when={props.promotion.trash.length}>
        {(count) => (
          <p class={styles.note}>
            휴지통에 버전 {count()}개가 있어요. 설정에서 7일 안에 복원할 수 있어요.
          </p>
        )}
      </Show>
    </>
  );
}

function Verdict(props: { promotion: PromotionDto; check: CheckDto }) {
  const text = createMemo(() => verdict(props.promotion, props.check));
  const found = () => (props.check.verdict === "defects" ? props.check.defects : []);
  return (
    <section>
      <Alert tone={text().tone} icon={text().icon} title={text().title}>
        {text().body}
        <Show when={props.check.verdict === "uncertain"}> {uncertainReason(props.check)}</Show>
      </Alert>
      <Show when={found().length}>
        <ul class={styles.defects}>
          <For each={found()}>
            {(found) => (
              <li>
                {defect(found.kind)}
                <Show when={found.start !== null || found.end !== null}>
                  <span class={styles.meta}>{range(found)}</span>
                </Show>
              </li>
            )}
          </For>
        </ul>
      </Show>
    </section>
  );
}

function VersionRow(props: { version: VersionDto; onOpen: () => void }) {
  return (
    <li class={styles.version}>
      <div class={styles.text}>
        <span class={styles.name}>
          <strong>{origins[props.version.origin]}</strong>
          <Show when={props.version.representative}>
            <StatusChip status="representative" pill />
          </Show>
        </span>
        <Show when={facts(props.version)}>
          {(line) => <span class={styles.meta}>{line()}</span>}
        </Show>
      </div>
      <Button size="sm" variant="ghost" icon="play" onClick={() => props.onOpen()}>
        열기
      </Button>
    </li>
  );
}

function facts(version: VersionDto) {
  const media = version.media;
  const quality = media
    ? media.kind === "audio"
      ? "오디오"
      : media.quality
        ? `${media.quality}p`
        : "영상"
    : undefined;
  const length = media?.length ? formatClock(media.length) : undefined;
  const covered = version.ranges.length
    ? `${version.origin === "excerpt" ? "남긴 구간" : "방송 구간"} ${ranges(version.ranges)}`
    : undefined;
  return [quality, length, covered].filter(Boolean).join(" · ");
}

/** What a provisional item waits for. */
function waiting(promotion: PromotionDto) {
  const facts: string[] = [];
  if (promotion.applying) facts.push("비교 결과를 적용하는 중");
  else if (promotion.saving) facts.push(`${stages[promotion.saving]} 저장 대기`);
  else if (promotion.nextProbe) facts.push(`${when(promotion.nextProbe)}에 YouTube 다시 확인`);
  const [replay, vod] = promotion.failures;
  if (replay) facts.push(`다시보기 저장 실패 ${replay}번`);
  if (vod) facts.push(`VOD 저장 실패 ${vod}번`);
  return facts.join(" · ") || "더 나은 버전을 기다려요";
}
