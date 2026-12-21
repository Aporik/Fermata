// A symbol such as © or ✌ is text unless a picture selector (U+FE0F), a skin tone or a joined
// emoji follows it. Skin tones, flags, keycaps and emoji joined into one count as one.
const EMOJI =
  /([0-9#*]\uFE0F?\u20E3|\p{Regional_Indicator}{2}|(?:\p{Emoji_Presentation}|\p{Extended_Pictographic}(?=\uFE0F|\p{Emoji_Modifier}|\u200D\p{Extended_Pictographic}))(?:\p{Emoji_Modifier}|[\u{E0020}-\u{E007F}]+|\uFE0F)*(?:\u200D\p{Extended_Pictographic}\uFE0F?\p{Emoji_Modifier}?)*)/u;

/** `text` in parts, of which every second one, from the second on, is a single emoji. */
export function splitEmoji(text: string): string[] {
  return text.split(EMOJI);
}
