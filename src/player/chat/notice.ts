/**
 * YouTube's English sentence about a membership in Korean, or as it is where it says something
 * else, such as a channel's own words.
 */
export function noticeInKorean(sentence: string): string {
  const text = sentence.trim();
  const member = /^Member for (\d+) (month|year)s?$/.exec(text);
  if (member) return `회원 가입 기간: ${Number(member[1]) * (member[2] === "year" ? 12 : 1)}개월`;
  const welcome = /^Welcome to (.+)!$/.exec(text);
  if (welcome) return `${welcome[1]}에 오신 것을 환영합니다`;
  const sent = /^(?:Sent|Gifted) (\d+)(?: (.+?))??(?: gift)? memberships?$/.exec(text);
  if (sent) return `${sent[2] ? `${sent[2]} ` : ""}멤버십 선물 ${sent[1]}개를 보냄`;
  const received = /^received a gift membership by (.+)$/.exec(text);
  if (received) return `${received[1]}님에게 멤버십을 선물받았습니다`;
  return sentence;
}
