import type {
  ActionDto,
  BatchId,
  BatchInputDto,
  ChannelId,
  ChannelPlanDto,
  ChannelPlaylistDto,
  ConditionDto,
  KindDto,
  LinkedSourceDto,
  PreviewDto,
  QualityDto,
  RuleInputDto,
  SourceId,
} from "../desktop/bindings";

/** Each channel's ordered rules for new items and one-time batches for old ones. */
export interface PlansSource {
  /** The rules and batches of a channel. `null` for one that is gone or links no YouTube channel. */
  plan(channel: ChannelId): Promise<ChannelPlanDto | null>;
  /** Replaces a channel's rules, in order. */
  setRules(channel: ChannelId, rules: RuleInputDto[]): Promise<ChannelPlanDto>;
  preview(channel: ChannelId, condition: ConditionDto): Promise<PreviewDto>;
  /** The playlists of a linked YouTube channel as its Playlists tab last listed them. `null` before a read. */
  savedChannelPlaylists(source: SourceId): Promise<ChannelPlaylistDto[] | null>;
  /** Reads the Playlists tab of a linked YouTube channel now, and keeps what it lists. */
  channelPlaylists(source: SourceId): Promise<ChannelPlaylistDto[]>;
  /** The image that a channel's Playlists tab showed for the playlist `id`, which `image` names. */
  channelPlaylistImage(id: string, image: string): string;
  /** Starts the batches that have something to save. */
  startBatches(channel: ChannelId, batches: BatchInputDto[]): Promise<ChannelPlanDto>;
  /** Cancels the saves of a batch that have not started. */
  stopBatch(batch: BatchId): Promise<ChannelPlanDto>;
  /** Takes a batch off the list. Its saves stay. */
  removeBatch(batch: BatchId): Promise<ChannelPlanDto>;
}

export const kinds: { value: KindDto; label: string }[] = [
  { value: "videos", label: "영상" },
  { value: "shorts", label: "Shorts" },
  { value: "live", label: "라이브" },
  { value: "posts", label: "게시글" },
];

export type ItemKind = Exclude<KindDto, "posts">;

/** The kinds that empty `kinds` takes. Posts are taken only by name. */
export const itemKinds: ItemKind[] = ["videos", "shorts", "live"];

export function takesPosts(condition: ConditionDto) {
  return !condition.playlists?.length && condition.kinds.includes("posts");
}

/** The playlist ID in a YouTube playlist URL, or a bare ID with a YouTube playlist prefix. */
export function playlistId(input: string) {
  const text = input.trim();
  if (!/^https?:\/\//i.test(text)) {
    // A bare word is a title filter unless it looks like a playlist ID.
    return /^(PL|UU|LL|FL|RD|OL)[\w-]{10,}$/.test(text) ? text : undefined;
  }
  let url: URL;
  try {
    url = new URL(text);
  } catch {
    return undefined;
  }
  if (!/^((www|m)\.)?youtube\.com$|^youtu\.be$/i.test(url.hostname)) return undefined;
  const id = url.searchParams.get("list") ?? "";
  return /^[\w-]+$/.test(id) ? id : undefined;
}

export type QualityChoice = "best" | "1080" | "720" | "480" | "360" | "audio";
export type ActionChoice = QualityChoice | "skip";

export const qualities: { value: QualityChoice; label: string }[] = [
  { value: "best", label: "최고 화질" },
  { value: "1080", label: "1080p 이하" },
  { value: "720", label: "720p 이하" },
  { value: "480", label: "480p 이하" },
  { value: "360", label: "360p 이하" },
  { value: "audio", label: "오디오만" },
];

export const actions: { value: ActionChoice; label: string }[] = [
  ...qualities.map(({ value, label }) => ({
    value,
    label: value === "audio" ? `${label} 다운로드` : `${label}로 다운로드`,
  })),
  { value: "skip", label: "다운로드 안 함" },
];

export function qualityOf(choice: QualityChoice): QualityDto {
  switch (choice) {
    case "best":
      return { kind: "best" };
    case "audio":
      return { kind: "audio" };
    default:
      return { kind: "height", height: Number(choice) };
  }
}

function choiceOf(quality: QualityDto): QualityChoice {
  switch (quality.kind) {
    case "best":
      return "best";
    case "audio":
      return "audio";
    case "height":
      return qualities.find((option) => option.value === String(quality.height))?.value ?? "best";
    default: {
      const _exhaustive: never = quality;
      return _exhaustive;
    }
  }
}

export function actionOf(choice: ActionChoice): ActionDto {
  return choice === "skip" ? { kind: "skip" } : { kind: "save", quality: qualityOf(choice) };
}

export function actionChoice(action: ActionDto): ActionChoice {
  return action.kind === "skip" ? "skip" : choiceOf(action.quality);
}

/** What a rule that takes only posts can do, since posts have no quality. */
export const postActions: { value: ActionChoice; label: string }[] = [
  { value: "best", label: "다운로드" },
  { value: "skip", label: "다운로드 안 함" },
];

export function takesOnlyPosts(condition: ConditionDto) {
  return takesPosts(condition) && condition.kinds.length === 1;
}

export function actionLabel(action: ActionDto, condition: ConditionDto) {
  const choice = actionChoice(action);
  if (takesOnlyPosts(condition)) return choice === "skip" ? "다운로드 안 함" : "다운로드";
  return actions.find((option) => option.value === choice)?.label ?? "";
}

export function qualityLabel(quality: QualityDto) {
  const choice = choiceOf(quality);
  return qualities.find((option) => option.value === choice)?.label ?? "";
}

/**
 * The name of a channel's YouTube channel, or its ID while the name is unknown. No two of `linked`
 * read the same.
 */
export function sourceLabel(id: string, linked: LinkedSourceDto[]) {
  const known = linked.find(({ source }) => source.id === id);
  if (!known?.name) return id;
  const { name, handle } = known;
  const twins = linked.filter((other) => other !== known && other.name === name);
  if (!twins.length) return name;
  const own = handle && twins.every((twin) => twin.handle !== handle);
  return `${name} (${own ? handle : id})`;
}

/** One line that says which items a condition of a channel that links `linked` takes. */
export function describeCondition(condition: ConditionDto, linked: LinkedSourceDto[]) {
  const parts: string[] = [];
  const playlists = condition.playlists?.length ?? 0;
  const taken = condition.kinds.length ? condition.kinds : itemKinds;
  parts.push(
    playlists
      ? `재생목록 ${playlists}개`
      : kinds
          .filter((kind) => taken.includes(kind.value))
          .map((kind) => kind.label)
          .join(", "),
  );
  if (condition.words.length)
    parts.push(`제목에 ${condition.words.map((word) => `“${word}”`).join(" 또는 ")}`);
  if (condition.sources && !playlists)
    parts.push(
      condition.sources.length === 1
        ? sourceLabel(condition.sources[0].id, linked)
        : `채널 ${condition.sources.length}개`,
    );
  return parts.join(" · ");
}
