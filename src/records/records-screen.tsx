import { Tabs, TabsPanel } from "@ui-sdk/solid/tabs";
import { createMemo, createSignal, Errored, Loading, Match, Switch } from "solid-js";
import type { ItemId, RecordsDto, UserWorkDto } from "../desktop/bindings";
import type { LibrarySource } from "../library/source";
import type { Organizer } from "../organize/organizer";
import type { PlayerSource } from "../player/source";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { PageTitle } from "../ui/components/heading";
import { LineTabs } from "../ui/components/line-tabs";
import { createKept } from "../ui/layout/kept-scroll";
import { Page, Panel } from "../ui/layout/panel";
import { Clips, ClipsSkeleton } from "./clips";
import { Notes, NotesSkeleton } from "./notes";
import type { Narrow } from "./record-area";
import styles from "./records-screen.module.css";
import { Shots, ShotsSkeleton } from "./shots";
import { channelsOf, clipsOf, narrow, notesOf, shotsOf, type Narrowing } from "./view";

type RecordTab = "screenshots" | "clips" | "notes";
const recordTabs: RecordTab[] = ["screenshots", "clips", "notes"];
const tabLabels: Record<RecordTab, string> = {
  screenshots: "스크린샷",
  clips: "클립",
  notes: "메모",
};

/** The tab last chosen, kept until Fermata quits. */
const [chosenTab, setChosenTab] = createSignal<RecordTab>();

function chooseTab(value: unknown) {
  const tab = recordTabs.find((tab) => tab === value);
  if (tab) setChosenTab(tab);
}

interface Sources {
  organizer: Organizer;
  library: LibrarySource;
  player: PlayerSource;
}

/** The person's screenshots, clips and notes across every item. */
export function RecordsScreen(props: Sources) {
  // Through the queue, so notes and screenshots still being saved are listed.
  const found = createMemo(() => props.organizer.enqueue(() => props.organizer.source().records()));
  return (
    <Panel>
      <Page>
        <PageTitle>내 기록</PageTitle>
        <Errored
          fallback={(error, retry) => (
            <Alert
              tone="danger"
              title="내 기록을 불러오지 못했어요"
              action={<Button onClick={retry}>다시 시도</Button>}
            >
              <ErrorText error={error()} />
            </Alert>
          )}
        >
          <Loading fallback={<RecordsSkeleton tab={chosenTab() ?? "screenshots"} />}>
            <Records
              found={found()}
              organizer={props.organizer}
              library={props.library}
              player={props.player}
            />
          </Loading>
        </Errored>
      </Page>
    </Panel>
  );
}

function RecordTabs(props: { count: (tab: RecordTab) => number | null }) {
  return (
    <div class={styles.tabs}>
      <LineTabs
        label="기록 종류"
        tabs={recordTabs.map((value) => ({
          value,
          label: tabLabels[value],
          count: props.count(value),
        }))}
      />
    </div>
  );
}

function RecordsSkeleton(props: { tab: RecordTab }) {
  const label = "내 기록 불러오는 중";
  return (
    <Tabs value={props.tab} onValueChange={chooseTab}>
      <RecordTabs count={() => null} />
      <Switch>
        <Match when={props.tab === "screenshots"}>
          <ShotsSkeleton label={label} />
        </Match>
        <Match when={props.tab === "clips"}>
          <ClipsSkeleton label={label} />
        </Match>
        <Match when={props.tab === "notes"}>
          <NotesSkeleton label={label} />
        </Match>
      </Switch>
    </Tabs>
  );
}

function Records(props: Sources & { found: RecordsDto }) {
  const items = createMemo(() => new Map(props.found.items.map((item) => [item.id, item])));
  /** The records with what was edited here. Items keep their order until the screen reopens. */
  const [records, setRecords] = createSignal<RecordsDto>(() => props.found);
  const save = (item: ItemId, { notes, clips }: UserWorkDto) =>
    setRecords((now) => ({
      ...now,
      work: now.work.map((one) => (one.item === item ? { ...one, notes, clips } : one)),
    }));
  const drop = (ids: string[]) =>
    setRecords((now) => ({
      ...now,
      screenshots: now.screenshots.filter(({ id }) => !ids.includes(id)),
    }));
  const shots = createMemo(() => shotsOf(records(), items()));
  const clips = createMemo(() => clipsOf(records(), items()));
  const notes = createMemo(() => notesOf(records(), items()));

  // The search and the channel hold for every tab, so its count tells where to look.
  const [query, setQuery] = createKept("records query", "");
  const [channel, setChannel] = createKept("records channel", "");
  const channels = createMemo(() => channelsOf(props.found.items));
  const narrowing: Narrow = {
    get query() {
      return query();
    },
    get channel() {
      // One whose menu is gone could not be cleared.
      const listed = channels().length > 1 && channels().some(({ value }) => value === channel());
      return listed ? channel() : "";
    },
    get channels() {
      return channels();
    },
    change: (to: Partial<Narrowing>) => {
      if (to.query !== undefined) setQuery(to.query);
      if (to.channel !== undefined) setChannel(to.channel);
    },
  };
  const found = {
    screenshots: createMemo(() => narrow(shots(), narrowing, ({ title }) => title)),
    clips: createMemo(() => narrow(clips(), narrowing, ({ clip }) => clip.name)),
    notes: createMemo(() => narrow(notes(), narrowing, ({ text }) => text)),
  };

  // Opens on what there is, and stays there when its last record is deleted.
  const first = createMemo((): RecordTab => {
    if (props.found.screenshots.length > 0) return "screenshots";
    if (props.found.work.some((work) => work.clips.length > 0)) return "clips";
    return props.found.work.length > 0 ? "notes" : "screenshots";
  });
  return (
    <Tabs value={chosenTab() ?? first()} onValueChange={chooseTab}>
      <RecordTabs count={(tab) => found[tab]().length} />
      <TabsPanel class={styles.panel} value="screenshots">
        <Shots
          shots={found.screenshots()}
          total={shots().length}
          narrow={narrowing}
          organizer={props.organizer}
          onDeleted={drop}
        />
      </TabsPanel>
      <TabsPanel class={styles.panel} value="clips">
        <Clips
          clips={found.clips()}
          total={clips().length}
          narrow={narrowing}
          organizer={props.organizer}
          player={props.player}
          onSaved={save}
        />
      </TabsPanel>
      <TabsPanel class={styles.panel} value="notes">
        <Notes
          notes={found.notes()}
          total={notes().length}
          narrow={narrowing}
          organizer={props.organizer}
          library={props.library}
          onSaved={save}
        />
      </TabsPanel>
    </Tabs>
  );
}
