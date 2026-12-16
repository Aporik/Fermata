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
} from "../desktop/bindings";

/** Each channel's ordered rules for new items and one-time batches for old ones. */
export interface PlansSource {
  /** Every channel with a linked YouTube channel. */
  list(): Promise<ChannelPlanDto[]>;
  /** Replaces a channel's rules, in order. */
  setRules(channel: ChannelId, rules: RuleInputDto[]): Promise<ChannelPlanDto>;
  preview(channel: ChannelId, condition: ConditionDto): Promise<PreviewDto>;
  startBatch(
    channel: ChannelId,
    condition: ConditionDto,
    quality: QualityDto,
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
];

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

export function actionLabel(action: ActionDto) {
  const choice = actionChoice(action);
  return actions.find((option) => option.value === choice)?.label ?? "";
}

export function qualityLabel(quality: QualityDto) {
  const choice = choiceOf(quality);
  return qualities.find((option) => option.value === choice)?.label ?? "";
}

/** One line that says which items a condition takes. */
export function describeCondition(condition: ConditionDto) {
  const parts: string[] = [];
  parts.push(
    condition.kinds.length
      ? kinds
          .filter((kind) => condition.kinds.includes(kind.value))
          .map((kind) => kind.label)
          .join(", ")
      : "모든 항목",
  );
  if (condition.words.length)
    parts.push(`제목에 ${condition.words.map((word) => `“${word}”`).join(" 또는 ")}`);
  if (condition.sources)
    parts.push(
      condition.sources.length === 1
        ? condition.sources[0].id
        : `채널 ${condition.sources.length}개`,
    );
  return parts.join(" · ");
}
