import type {
  ActionDto,
  BatchId,
  ChannelId,
  ChannelPlanDto,
  ConditionDto,
  KindDto,
  PreviewDto,
  QualityDto,
  RuleInputDto,
  SourceId,
} from "../desktop/bindings";

/** Each channel's ordered rules for new items and one-time batches for old ones. */
export interface PlansSource {
  /** Every channel with a linked YouTube channel. */
  list(): Promise<ChannelPlanDto[]>;
  /** Replaces a channel's rules, in order. */
  setRules(channel: ChannelId, rules: RuleInputDto[]): Promise<ChannelPlanDto>;
  preview(channel: ChannelId, condition: ConditionDto): Promise<PreviewDto>;
  /** The public playlists of a linked YouTube channel as `[id, name]`. Reads YouTube. */
  channelPlaylists(source: SourceId): Promise<[string, string][]>;
  startBatch(
    channel: ChannelId,
    condition: ConditionDto,
    quality: QualityDto,
    /** Takes only this many of the newest matches. `null` takes them all. */
    recent: number | null,
  ): Promise<ChannelPlanDto>;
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
  ...qualities.map(({ value, label }) => ({ value, label: `${label}로 저장` })),
  { value: "skip", label: "저장 안 함" },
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
  { value: "best", label: "저장" },
  { value: "skip", label: "저장 안 함" },
];

export function takesOnlyPosts(condition: ConditionDto) {
  return takesPosts(condition) && condition.kinds.length === 1;
}

export function actionLabel(action: ActionDto, condition: ConditionDto) {
  const choice = actionChoice(action);
  if (takesOnlyPosts(condition)) return choice === "skip" ? "저장 안 함" : "저장";
  return actions.find((option) => option.value === choice)?.label ?? "";
}

export function qualityLabel(quality: QualityDto) {
  const choice = choiceOf(quality);
  return qualities.find((option) => option.value === choice)?.label ?? "";
}

/** One line that says which items a condition takes. */
export function describeCondition(condition: ConditionDto) {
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
        ? condition.sources[0].id
        : `채널 ${condition.sources.length}개`,
    );
  return parts.join(" · ");
}
