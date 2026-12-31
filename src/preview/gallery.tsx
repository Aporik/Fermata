import type { JSX } from "@solidjs/web";
import { DialogClose } from "@ui-sdk/solid/dialog";
import { Tabs, TabsPanel } from "@ui-sdk/solid/tabs";
import { toast } from "@ui-sdk/solid/toast";
import { createSignal, For, Show } from "solid-js";
import { Alert } from "../ui/components/alert";
import { Avatar } from "../ui/components/avatar";
import { BrandBadge, BrandMark } from "../ui/components/brand";
import { Button, IconButton } from "../ui/components/button";
import { Combobox } from "../ui/components/combobox";
import { CancelButton, confirm, ConfirmDialog, Dialog } from "../ui/components/dialog";
import { Empty } from "../ui/components/empty";
import { Field, SearchField } from "../ui/components/field";
import { PageTitle, SectionHead } from "../ui/components/heading";
import { Icon, icons, type IconName } from "../ui/components/icon";
import { ImageViewer } from "../ui/components/image-viewer";
import { Kbd } from "../ui/components/kbd";
import { LineTabs } from "../ui/components/line-tabs";
import {
  ContextMenu,
  Menu,
  MenuCheckbox,
  MenuGroup,
  MenuItem,
  MenuRadio,
  MenuSeparator,
  MenuSub,
} from "../ui/components/menu";
import {
  Popover,
  PopoverCheck,
  PopoverItem,
  PopoverNew,
  PopoverRadio,
  PopoverSeparator,
} from "../ui/components/popover";
import { NameForm } from "../ui/components/name-form";
import { MiddleCut } from "../ui/components/middle-cut";
import { Progress } from "../ui/components/progress";
import { GlassTabs, Segmented } from "../ui/components/segmented";
import { Select } from "../ui/components/select";
import { SettingBox, SettingRow, SwitchRow } from "../ui/components/setting-row";
import { Slider } from "../ui/components/slider";
import { SuggestField } from "../ui/components/suggest-field";
import { StatusChip, statuses, type Status, type StatusBadge } from "../ui/components/status";
import { Switch } from "../ui/components/switch";
import { Thumbnail } from "../ui/components/thumbnail";
import { TimeField } from "../ui/components/time-field";
import { ToastHost } from "../ui/components/toast";
import { artwork } from "./artwork";
import styles from "./gallery.module.css";

const surfaces = ["--surface", "--raised", "--hover", "--active", "--press", "--primary"];
const textSizes = ["--text-badge", "--text-xs", "--text-sm", "--text-base", "--text-xl"];
const springs = ["--spring-snap", "--spring-move", "--spring-pop"];
const spaces = [2, 4, 6, 8, 10, 12, 14, 16, 20, 24, 28, 32, 40, 48, 56, 64];
const sorts = [
  { value: "newest", label: "최신순" },
  { value: "oldest", label: "오래된순" },
  { value: "title", label: "제목순" },
];
const formats = [
  { value: "video", label: "영상", icon: "film" },
  { value: "sound", label: "소리만", icon: "music" },
] as const;
const tabs = [
  { value: "chat", label: "채팅" },
  { value: "songs", label: "세트리스트" },
  { value: "memo", label: "메모" },
];

/** What a download shows, in its order, and what stops it. */
const badges: StatusBadge[] = [
  { status: "queued" },
  { status: "downloading", label: "준비 중", progress: null },
  { status: "downloading", label: "38%", progress: 38 },
  { status: "downloading", label: "마무리 중", progress: null },
  { status: "downloading", label: "채팅 62%", icon: "comment" },
  {
    status: "queued",
    label: "재시도 대기",
    detail: "YouTube가 요청을 제한했어요 · 재시도 대기 중",
  },
  { status: "signInNeeded", detail: "로그인해야 볼 수 있는 영상이에요" },
  { status: "failed", detail: "아카이브에 저장하지 못했어요" },
];

/** The last one fails to load. */
const pictures = [
  { width: 1920, height: 1080, alt: "가로 사진" },
  { width: 900, height: 5400, alt: "아주 긴 사진" },
  { width: 6000, height: 700, alt: "아주 넓은 사진" },
  { width: 240, height: 240, alt: "작은 사진" },
  { width: 1200, height: 1600, alt: "세로 사진" },
].map((picture, index) => ({ ...picture, src: artwork(index + 6, picture) }));
const broken = { src: "/no-such-picture.png", alt: "없는 사진" };

export function Gallery() {
  const [sort, setSort] = createSignal("newest");
  const [model, setModel] = createSignal("");
  const [quality, setQuality] = createSignal("title");
  const [membersOnly, setMembersOnly] = createSignal(true);
  const [format, setFormat] = createSignal<(typeof formats)[number]["value"]>("video");
  const [automatic, setAutomatic] = createSignal(true);
  const [sortPage, setSortPage] = createSignal(false);
  const [found, setFound] = createSignal("");
  const [time, setTime] = createSignal(192);
  const [query, setQuery] = createSignal("");
  const [seek, setSeek] = createSignal(80);
  const [volume, setVolume] = createSignal(60);
  const [answer, setAnswer] = createSignal("아직 묻지 않았어요.");
  const [moved, setMoved] = createSignal(false);

  async function ask() {
    const agreed = await confirm({
      title: "이 재생목록을 삭제할까요?",
      description: "재생목록만 사라지고 영상은 그대로 남아요.",
      detail: "영상 6개",
      confirmLabel: "재생목록 삭제",
      danger: true,
    });
    setAnswer(agreed ? "삭제를 골랐어요." : "취소했어요.");
  }

  return (
    <main class={styles.gallery}>
      <Group title="브랜드">
        <Row>
          <BrandBadge />
          <BrandMark size={48} />
        </Row>
      </Group>

      <Group title="면과 글자">
        <Row>
          <For each={surfaces}>
            {(token) => (
              <div class={styles.swatch}>
                <div style={{ background: `var(${token})` }} />
                {token}
              </div>
            )}
          </For>
        </Row>
        <For each={textSizes}>
          {(token) => (
            <p style={{ "font-size": `var(${token})` }}>느린 오후 Fermata ひととき 0123</p>
          )}
        </For>
      </Group>

      <Group title="움직임과 간격">
        <Row>
          <Button variant="outline" icon="swap" onClick={() => setMoved(!moved())}>
            움직이기
          </Button>
        </Row>
        <For each={springs}>
          {(token) => (
            <div class={styles.spring}>
              {token}
              <div>
                <i
                  data-moved={moved() ? "" : undefined}
                  style={{ transition: `translate var(${token})` }}
                />
              </div>
            </div>
          )}
        </For>
        <Row>
          <For each={spaces}>
            {(space) => (
              <div class={styles.space}>
                <div style={{ width: `var(--space-${space})` }} />
                {space}
              </div>
            )}
          </For>
        </Row>
      </Group>

      <Group title="버튼">
        <Row>
          <Button variant="primary" icon="add">
            채널 추가
          </Button>
          <Button icon="refresh">새로 고침</Button>
          <Button variant="outline">취소</Button>
          <Button variant="ghost">건너뛰기</Button>
          <Button variant="danger" icon="trash">
            삭제
          </Button>
          <Button variant="glass" icon="edit">
            편집
          </Button>
          <Button variant="glass" icon="fileText" count={3}>
            원문
          </Button>
        </Row>
        <Row>
          <Button variant="primary" size="sm">
            작게
          </Button>
          <Button size="lg" trailingIcon="chevronDown">
            크게
          </Button>
          <Button disabled>비활성</Button>
          <Button onClick={() => new Promise((resolve) => setTimeout(resolve, 2000))}>
            2초 걸리는 일
          </Button>
        </Row>
        <Row>
          <IconButton icon="more" label="더 보기" />
          <IconButton icon="filter" label="필터" variant="secondary" size="lg" />
          <IconButton icon="close" label="닫기" variant="outline" size="sm" />
          <IconButton icon="moreVertical" label="영상 메뉴" shape="tall" />
          <IconButton icon="clip" label="클립" shape="tool" />
          <IconButton icon="trash" label="삭제" variant="danger" />
          <IconButton icon="download" label="다운로드" disabled />
        </Row>
      </Group>

      <Group title="메뉴와 팝업">
        <Row>
          <Menu
            trigger={(trigger) => (
              <Button {...trigger} trailingIcon="chevronDown">
                {sorts.find((option) => option.value === sort())?.label}
              </Button>
            )}
          >
            <MenuRadio value={sort()} options={sorts} onChange={setSort} />
          </Menu>
          <Menu
            trigger={(trigger) => (
              <IconButton {...trigger} icon="filter" label="필터" variant="secondary" />
            )}
          >
            <MenuGroup label="필터">
              <MenuCheckbox label="회원 전용" checked={membersOnly()} onChange={setMembersOnly} />
            </MenuGroup>
          </Menu>
          <Menu trigger={(trigger) => <IconButton {...trigger} icon="more" label="영상 메뉴" />}>
            <MenuItem icon="multiviewAdd">멀티뷰에 추가</MenuItem>
            <MenuSub icon="playlistAdd" label="재생목록에 저장">
              <MenuItem>비 오는 날</MenuItem>
              <MenuItem>밤샘 작업</MenuItem>
            </MenuSub>
            <MenuItem icon="download" disabled>
              다운로드
            </MenuItem>
            <MenuSeparator />
            <MenuItem icon="trash" danger onSelect={ask}>
              삭제
            </MenuItem>
          </Menu>
          <Popover
            title="새 재생목록"
            trigger={(trigger) => (
              <Button {...trigger} icon="add">
                새 재생목록
              </Button>
            )}
          >
            <NameForm
              focused
              label="재생목록 이름"
              placeholder="재생목록 이름"
              submitLabel="재생목록 만들기"
              onSubmit={setAnswer}
            />
          </Popover>
          <Popover
            title={sortPage() ? "정렬" : "보기 설정"}
            onBack={sortPage() ? () => setSortPage(false) : undefined}
            onOpenChange={(open) => open && setSortPage(false)}
            trigger={(trigger) => <Button {...trigger}>보기 설정</Button>}
          >
            <Show
              when={sortPage()}
              fallback={
                <div>
                  <PopoverCheck
                    label="회원 전용"
                    checked={membersOnly()}
                    onChange={setMembersOnly}
                  />
                  <PopoverItem
                    icon="filter"
                    label="정렬"
                    value={sorts.find((option) => option.value === sort())?.label}
                    onSelect={() => setSortPage(true)}
                  />
                </div>
              }
            >
              <PopoverRadio label="정렬" value={sort()} options={sorts} onChange={setSort} />
            </Show>
          </Popover>
          <Popover
            title="재생목록에 저장"
            trigger={(trigger) => (
              <Button {...trigger} icon="playlistAdd">
                재생목록에 저장
              </Button>
            )}
          >
            <PopoverCheck label="비 오는 날" checked={membersOnly()} onChange={setMembersOnly} />
            <PopoverSeparator />
            <PopoverNew
              label="새 재생목록"
              placeholder="재생목록 이름"
              submitLabel="만들기"
              onSubmit={setAnswer}
            />
          </Popover>
          <ContextMenu
            menu={<MenuItem icon="search">곡 검색</MenuItem>}
            render={(trigger, content) => (
              <ul>
                <li {...trigger} tabindex={0}>
                  여기를 우클릭
                  {content}
                </li>
              </ul>
            )}
          />
          <Select label="화질" value={quality()} options={sorts} onChange={setQuality} />
          <Select label="고정" value="newest" options={sorts} disabled onChange={() => {}} />
        </Row>
      </Group>

      <Group title="대화상자와 알림">
        <Row>
          <Dialog
            title="채널 추가"
            trigger={(trigger) => <Button {...trigger}>대화상자</Button>}
            actions={
              <>
                <CancelButton />
                <DialogClose
                  render={(close) => (
                    <Button {...close} variant="primary">
                      채널 추가
                    </Button>
                  )}
                />
              </>
            }
          >
            <div class={styles.form}>
              <Field label="채널 주소" placeholder="https://www.youtube.com/@channel" />
            </div>
          </Dialog>
          <Button variant="danger" onClick={ask}>
            삭제 확인
          </Button>
          {answer()}
        </Row>
        <Row>
          <Button
            onClick={() =>
              toast.success("재생목록에 저장했어요", {
                description: "비 오는 날",
                action: { label: "되돌리기", onAction: () => setAnswer("되돌렸어요.") },
              })
            }
          >
            저장 알림
          </Button>
          <Button onClick={() => toast.error("영상을 다운로드하지 못했어요")}>오류 알림</Button>
        </Row>
        <Alert
          tone="warning"
          title="로그인이 필요해요"
          action={<Button variant="outline">로그인</Button>}
        >
          회원 전용 영상 한 개를 기다리고 있어요.
        </Alert>
        <Alert tone="danger" title="저장 공간에 연결할 수 없어요">
          디스크를 다시 연결하면 이어서 다운로드해요.
        </Alert>
        <Alert tone="info" title="첫 목록을 모으고 있어요">
          최근 영상부터 차례로 나타나요.
        </Alert>
      </Group>

      <Group title="고르기">
        <Row>
          <Segmented label="형식" value={format()} options={[...formats]} onChange={setFormat} />
          <Switch label="자동 다운로드" checked={automatic()} onChange={setAutomatic} />
          <Switch label="고정" checked disabled onChange={() => {}} />
        </Row>
        <Tabs defaultValue="chat">
          <LineTabs label="선 탭" tabs={tabs} />
          <For each={tabs}>
            {(tab) => <TabsPanel value={tab.value}>{tab.label} 내용</TabsPanel>}
          </For>
        </Tabs>
        <Tabs defaultValue="chat" class={styles.glassDemo}>
          <GlassTabs label="유리 탭" tabs={tabs} />
          <For each={tabs}>
            {(tab) => <TabsPanel value={tab.value}>{tab.label} 내용</TabsPanel>}
          </For>
        </Tabs>
      </Group>

      <Group title="설정 행">
        <SettingBox>
          <SwitchRow
            name="자동 다운로드"
            hint="새 영상을 다운로드해요."
            checked={automatic()}
            onChange={setAutomatic}
          />
          <SettingRow name="보관함" note="E:\보관함">
            <Button size="sm">바꾸기</Button>
          </SettingRow>
        </SettingBox>
      </Group>

      <Group title="입력">
        <SearchField label="제목과 채널 검색" keys="Ctrl K" value={query()} onInput={setQuery} />
        <Combobox
          label="정렬 검색"
          query={found()}
          onQueryChange={setFound}
          options={sorts}
          optionIcon="filter"
          onSelect={(value) => {
            setSort(value);
            setFound("");
          }}
          createLabel="새 곡 추가"
          onCreate={() => setFound("")}
        />
        <Row>
          <TimeField
            label="시작 시간"
            value={time()}
            max={3600}
            onChange={setTime}
            presets={[{ icon: "reset", label: "원래 시간", seconds: () => 192 }]}
          />
        </Row>
        <Field label="채널 이름" defaultValue="느린오후 녹음실" />
        <Field label="채널 주소" defaultValue="ftp://" error="YouTube 채널 주소를 넣어 주세요." />
        <Field label="아티스트" inline defaultValue="물결다방" />
        <SuggestField
          label="모델"
          value={model()}
          onValueChange={setModel}
          suggestions={["gemma-4-12b-it", "gemma-4-e4b-it"]}
        />
        <Field label="연결된 주소" defaultValue="youtube.com/@slow-afternoon" disabled />
      </Group>

      <Group title="진행과 재생">
        <Progress label="영상 다운로드" value={42} />
        <Progress label="채팅 다운로드" note="약 3분 남음" value={60} />
        <Progress label="목록 확인" value={null} />
        <div class={styles.player}>
          <Slider
            kind="seek"
            label="재생 위치"
            value={seek()}
            max={240}
            format={(value) => `${value}초`}
            onChange={setSeek}
            holes={[
              { start: 0, end: 40 },
              { start: 150, end: 175 },
              { start: 210, end: 211 },
            ]}
          />
          <Slider
            kind="volume"
            label="음량"
            value={volume()}
            max={100}
            format={(value) => `${value}%`}
            onChange={setVolume}
          />
        </div>
      </Group>

      <Group title="상태">
        <Row>
          <For each={Object.keys(statuses) as Status[]}>
            {(status) => <StatusChip status={status} />}
          </For>
        </Row>
        <Row>
          단축키 <Kbd>Ctrl K</Kbd>
        </Row>
        <MiddleCut text={`${"이름이 아주 긴 연속 방송 ".repeat(12)}part 07`} lines={1} />
        <MiddleCut text={`${"이름이 아주 긴 연속 방송 ".repeat(24)}part 08`} lines={2} />
        <PageTitle action={<Button size="sm">동작</Button>}>페이지 제목</PageTitle>
        <PageTitle parent={{ label: "홈", href: "#" }} count={7}>
          이어보기
        </PageTitle>
        <SectionHead count={3} action={<Button size="sm">모두 보기</Button>}>
          섹션 제목
        </SectionHead>
      </Group>

      <Group title="썸네일과 프로필">
        <div class={styles.thumbnails}>
          <Thumbnail image={artwork(1)} badge="42:18" watched={0.4} />
          <For each={badges}>
            {(badge) => <Thumbnail image={artwork(1)} badge="1:10:05" status={badge} />}
          </For>
          <Thumbnail image={artwork(2)} status="fileMissing" badge="3:20" />
          <Thumbnail image={artwork(3)} status="live" badge="녹화 중" />
          <Thumbnail shape="row" image={artwork(4)} />
          <Thumbnail shape="compact" />
        </div>
        <Row>
          <Avatar name="느린오후 녹음실" size="xs" />
          <Avatar name="느린오후 녹음실" size="sm" />
          <Avatar name="물결다방" size="md" />
          <Avatar name="Mokuyo" size="lg" />
          <Avatar name="별밤" image={artwork(5)} size="lg" />
        </Row>
      </Group>

      <Group title="이미지 뷰어">
        <PictureRow />
      </Group>

      <Group title="빈 상태">
        <Empty
          icon="playlist"
          title="재생목록이 없어요"
          action={<Button variant="primary">재생목록 만들기</Button>}
        />
        <Empty icon="download" title="다운로드한 영상이 없어요">
          영상을 우클릭해 다운로드하세요.
        </Empty>
      </Group>

      <Group title="아이콘">
        <Row>
          <For each={Object.keys(icons) as IconName[]}>
            {(name) => <Icon name={name} size={20} />}
          </For>
        </Row>
      </Group>

      <ConfirmDialog />
      <ToastHost />
    </main>
  );
}

function PictureRow() {
  const [open, setOpen] = createSignal(false);
  const [index, setIndex] = createSignal(0);
  const images = [...pictures, broken];
  const buttons: HTMLButtonElement[] = [];
  return (
    <Row>
      <For each={images}>
        {(image, at) => (
          <button
            ref={(button) => (buttons[at()] = button)}
            type="button"
            class={styles.picture}
            aria-label={`${image.alt} 크게 보기`}
            onClick={() => {
              setIndex(at());
              setOpen(true);
            }}
          >
            <img src={image.src} alt="" draggable="false" />
          </button>
        )}
      </For>
      <ImageViewer
        open={open()}
        onOpenChange={setOpen}
        images={images}
        index={index()}
        onIndexChange={setIndex}
        origin={(at) => buttons[at]}
        details={images[index()].alt}
        actions={<IconButton icon="copy" label="복사" variant="glass" size="lg" />}
      />
    </Row>
  );
}

function Group(props: { title: string; children: JSX.Element }) {
  return (
    <section class={styles.group}>
      <h2>{props.title}</h2>
      {props.children}
    </section>
  );
}

function Row(props: { children: JSX.Element }) {
  return <div class={styles.row}>{props.children}</div>;
}
