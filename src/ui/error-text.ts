/** What an error means to the person. */
export interface ErrorText {
  /** What happened and what the person can do. */
  text: string;
  /** The error as Fermata's core wrote it, to copy into a report. */
  detail: string;
}

const unknown = "오류가 생겼어요. 다시 시도하고, 계속되면 앱을 다시 시작하세요.";
const offline = "인터넷에 연결하지 못했어요. 연결을 확인하고 다시 시도하세요.";
const unreached = "YouTube에 연결하지 못했어요. 인터넷 연결을 확인하고 다시 시도하세요.";
const disconnected = "아카이브에 연결할 수 없어요. 드라이브를 연결하고 다시 시도하세요.";
const limited = "YouTube가 요청을 제한하고 있어요. 잠시 뒤 다시 시도하세요.";
const unlisted = "YouTube가 채널 목록을 주지 않았어요. 잠시 뒤 다시 시도하세요.";
const signedOut = "YouTube 로그인이 필요해요. 설정에서 다시 로그인하세요.";
const unreadable = "YouTube의 응답을 알아보지 못했어요. 잠시 뒤 다시 시도하세요.";
const noDrive = "드라이브에 연결할 수 없어요. 연결을 확인하고 다시 시도하세요.";
const gone = "아카이브에 없는 영상이에요. 화면을 다시 열어 확인하세요.";
const noMedia = "저장한 파일이 없어요. 영상을 먼저 다운로드하세요.";
const inside = "아카이브 안은 고를 수 없어요. 다른 위치를 고르세요.";
const damaged = "아카이브의 기록 파일을 읽지 못했어요. 파일이 손상됐는지 확인하세요.";
const index = "Fermata의 검색 정보를 읽지 못했어요. 앱을 다시 시작하세요.";
const queued = "이미 작업 중이에요. 끝날 때까지 기다리세요.";
const early = "YouTube가 방송을 아직 처리하고 있어요. 나중에 다시 시도하세요.";
const tool = "앱에 포함된 도구가 없어요. Fermata를 다시 설치하세요.";

/** Windows error codes, which Rust writes after a sentence in the language of Windows. */
const windows: Record<number, string> = {
  2: "파일이나 폴더를 찾을 수 없어요. 옮기거나 지웠는지 확인하세요.",
  3: "폴더를 찾을 수 없어요. 드라이브가 연결됐는지, 폴더를 옮기지 않았는지 확인하세요.",
  5: "파일에 접근할 권한이 없어요. 폴더 권한이나 보안 프로그램을 확인하세요.",
  15: noDrive,
  19: "쓰기가 금지된 드라이브예요. 쓰기 금지를 풀고 다시 시도하세요.",
  21: noDrive,
  23: "드라이브를 읽거나 쓰지 못했어요. 드라이브에 문제가 없는지 확인하세요.",
  32: "다른 프로그램이 파일을 쓰고 있어요. 그 프로그램을 닫고 다시 시도하세요.",
  33: "다른 프로그램이 파일을 쓰고 있어요. 그 프로그램을 닫고 다시 시도하세요.",
  39: "디스크에 남은 공간이 없어요. 공간을 비우고 다시 시도하세요.",
  53: noDrive,
  55: noDrive,
  59: noDrive,
  64: noDrive,
  67: noDrive,
  112: "디스크에 남은 공간이 없어요. 공간을 비우고 다시 시도하세요.",
  433: noDrive,
  1117: "드라이브를 읽거나 쓰지 못했어요. 드라이브에 문제가 없는지 확인하세요.",
  1155: "이 파일을 열 프로그램이 없어요. Windows 설정에서 기본 앱을 고르세요.",
  1167: noDrive,
  1392: "드라이브를 읽거나 쓰지 못했어요. 드라이브에 문제가 없는지 확인하세요.",
  10050: offline,
  10051: offline,
  10053: offline,
  10054: offline,
  10060: offline,
  10061: offline,
  10065: offline,
  11001: offline,
};

/** What the libraries under the core say. */
const libraries: [RegExp, string][] = [
  [/http status: (?:403|429)/, limited],
  [/http status: \d+/, "서버가 요청을 처리하지 못했어요. 잠시 뒤 다시 시도하세요."],
  [/host not found|connection failed|timeout: |native-tls: /, offline],
  [
    /database or disk is full|No space left on device/,
    "디스크에 남은 공간이 없어요. 공간을 비우고 다시 시도하세요.",
  ],
  [/database is locked|disk image is malformed/, index],
];

/**
 * What the core says, spelled as in its Rust source, where `{}` stands for anything. The first
 * match counts, so a cause comes before what it made fail. A test looks each one up in the source.
 */
export const said: [string, string][] = [
  ["the Archive at {0} is disconnected", disconnected],
  ["the Archive is disconnected", disconnected],
  ["the Archive is not connected", disconnected],
  ["no Archive is open", disconnected],
  [
    "another Fermata instance is using {0}",
    "다른 Fermata가 이 아카이브를 쓰고 있어요. 그 창을 닫고 다시 시도하세요.",
  ],
  [
    "{0} now holds a different record. Scan the Archive again",
    "아카이브 파일이 앱 밖에서 바뀌었어요. 앱을 다시 시작하세요.",
  ],
  [
    "written by a newer version of Fermata, in record format {0}",
    "더 새로운 Fermata가 쓴 기록이에요. Fermata를 업데이트하세요.",
  ],
  ["{path} cannot be read: {source}", damaged],
  ["{0} is not a Fermata Archive", "Fermata 아카이브 폴더가 아니에요. 다른 폴더를 고르세요."],
  ["{0} already contains files", "비어 있지 않은 폴더예요. 빈 폴더를 고르세요."],
  ["channel {0} already exists", "이미 추가한 채널이에요."],
  [
    "channel {0} is not in the Archive, or its record is ambiguous",
    "아카이브에 없는 채널이에요. 화면을 다시 열어 확인하세요.",
  ],
  ["channel {channel} not found", "아카이브에 없는 채널이에요. 화면을 다시 열어 확인하세요."],
  ["item {0} is not in the Archive, or its record or owner is ambiguous", gone],
  ["the item is not in the Archive", gone],
  ["missing item", gone],
  ["collection {0} is not in the Archive", "이미 지운 목록이에요."],
  ["version {0} is not in the trash", "휴지통에 이미 없는 파일이에요."],
  ["version {0} is not listed in its item", "이미 없는 파일이에요. 화면을 다시 열어 확인하세요."],
  ["version {} is no longer in the item", "클립의 원본 파일이 없어져 내보낼 수 없어요."],
  ["the item has no media", noMedia],
  [
    "the item has nothing to play",
    "재생할 파일이 없어요. 삭제한 영상은 설정의 휴지통에서 복원하세요.",
  ],
  ["the item is being recorded", "녹화 중이에요. 녹화가 끝난 뒤 삭제하세요."],
  ["the item is being saved", "다운로드 중이에요. 끝나거나 취소한 뒤 삭제하세요."],
  [
    "the versions of the item are being compared",
    "방송을 마무리하는 중이에요. 끝난 뒤 삭제하세요.",
  ],
  ["the clip is no longer in the item", "이미 지운 클립이에요."],
  ["the clip is already exporting", queued],
  ["the export was cancelled", "내보내기를 취소했어요."],
  ["the folder is inside the Archive", inside],
  ["nothing of the clip is saved", "저장한 영상에 이 클립의 장면이 없어요."],
  ["the clip has no picture", "클립에 화면이 없어요. 소리만 내보내세요."],
  ["the clip has no sound", "클립에 소리가 없어요. 영상으로 내보내세요."],
  [
    "the clip joins files of different formats, which only an exact export can join",
    "형식이 다른 파일이 이어져 있어요. 정확하게 잘라 내보내세요.",
  ],
  ["ffprobe could not read {0}", "미디어 파일을 읽지 못했어요. 파일이 재생되는지 확인하세요."],
  ["{0} has no audio or video that Fermata can import", "가져올 영상이나 소리가 없는 파일이에요."],
  ["{0} is already being imported", "이미 가져오고 있는 파일이에요."],
  ["{0} is inside the Archive", inside],
  ["{0:?} is not a YouTube video ID", "YouTube 영상 ID가 아니에요. 11자리 ID를 확인하세요."],
  ["{0} entries still need a channel", "채널을 고르지 않은 파일이 있어요. 채널을 고르세요."],
  ["Fermata's bundled {0} is missing", tool],
  ["Fermata is quitting", "앱을 종료하고 있어요. 다시 열어 시도하세요."],
  ["the batch no longer exists", "이미 끝난 작업이에요."],
  [
    "Enter a YouTube channel URL, handle, ID or name",
    "채널을 알아보지 못했어요. 채널 주소, @핸들, 이름을 입력하세요.",
  ],
  ["YouTube channel not found", "채널을 찾을 수 없어요. 주소나 핸들을 확인하세요."],
  ["YouTube limited requests (HTTP {0})", limited],
  ["YouTube limited image requests (HTTP {0})", limited],
  ["YouTube is limiting requests", limited],
  ["YouTube is limiting signed-in requests until {0}", limited],
  ["YouTube found nothing (HTTP 404)", "YouTube에 없는 페이지예요. 지워졌거나 주소가 바뀌었어요."],
  ["YouTube could not be reached", unreached],
  ["YouTube did not list the channels. Try again", unlisted],
  ["YouTube did not list that channel. Try again", unlisted],
  [
    "YouTube does not accept these cookies. Export them again",
    "YouTube가 이 쿠키를 받지 않아요. 쿠키 파일을 다시 내보내세요.",
  ],
  ["the cookie file is larger than 4 MiB", "쿠키 파일이 아니에요. cookies.txt 파일을 고르세요."],
  [
    "line {0} is not a Netscape cookie line with 7 tab-separated fields",
    "cookies.txt 형식이 아니에요. Netscape 형식으로 다시 내보내세요.",
  ],
  [
    "the file has no youtube.com sign-in cookies",
    "YouTube 로그인 쿠키가 없는 파일이에요. 로그인한 창에서 다시 내보내세요.",
  ],
  ["reading the cookie file failed: {error}", "쿠키 파일을 읽지 못했어요. 파일을 확인하세요."],
  ["the cookie file could not be stored: {0}", "쿠키를 저장하지 못했어요. 다시 시도하세요."],
  [
    "YouTube kept acting as the other channel. Sign out and sign in again to act as your own channel",
    "YouTube가 다른 채널로 남아 있어요. 로그아웃하고 다시 로그인하세요.",
  ],
  [
    "YouTube did not switch to that channel. Try again",
    "YouTube가 채널을 바꾸지 않았어요. 다시 시도하세요.",
  ],
  [
    "the YouTube profile still holds a sign-in. Try again",
    "아직 로그아웃되지 않았어요. 다시 시도하세요.",
  ],
  ["sign out before importing a cookie file", "이미 로그인했어요. 먼저 로그아웃하세요."],
  ["sign out first", "이미 로그인했어요. 먼저 로그아웃하세요."],
  ["not signed in", signedOut],
  ["no one is signed in", signedOut],
  [
    "the YouTube profile could not be read. Try again",
    "로그인 정보를 읽지 못했어요. 다시 시도하세요.",
  ],
  ["{} request failed: {source}", unreached],
  ["Unexpected YouTube channel response", unreadable],
  ["unexpected {} response: {reason}", unreadable],
  ["unexpected posts response: {0}", unreadable],
  ["post image is unavailable (HTTP {0})", "YouTube에 이 이미지가 없어요."],
  ["post image fetch failed: {0}", unreached],
  ["the post holds no such image", "저장한 이미지가 없어요."],
  ["not a link Fermata opens", "열 수 없는 링크예요."],
  ["broadcast is not ready for analysis", early],
  ["broadcast has not ended", "방송이 아직 끝나지 않았어요. 끝난 뒤 다시 시도하세요."],
  ["analysis already queued", queued],
  ["transcript already queued", queued],
  ["summary already queued", queued],
  [
    "the summary model needs more free video memory",
    "비디오 메모리가 부족해요. 다른 프로그램을 닫고 다시 시도하세요.",
  ],
  ["answer summary is unavailable", "근거 정리를 쓸 수 없는 설정이에요."],
  ["there is no earlier yt-dlp to roll back to", "되돌릴 이전 버전이 없어요."],
  ["yt-dlp {} is no longer there", "이전 버전의 파일이 없어 되돌릴 수 없어요."],
  [
    "another Fermata window manages yt-dlp, or its record could not be read",
    "다른 Fermata가 다운로드 도구를 관리하고 있어요. 그 창을 닫고 다시 시작하세요.",
  ],
  ["the Workspace uses schema {0}, which this version cannot open", index],
  ["the Workspace does not index this Archive", index],
  ["the index contains an unreadable row: {0}", index],
  ["the Workspace contains an unreadable time: {0}", index],
];

/** The fixed words of a Rust message, with anything between them. */
function pattern(message: string) {
  const words = message
    .split(/\{[^}]*\}/)
    .map((part) => part.replace(/[.*+?^${}()|[\]\\]/g, String.raw`\$&`));
  return new RegExp(words.join("[^]*?"));
}

const spoken = said.map(([message, text]) => [pattern(message), text] as const);

/** What the error behind `detail` means, where Fermata knows it. */
export function knownCause(detail: string) {
  const code = /\(os error (\d+)\)/.exec(detail)?.[1];
  return (
    (code ? windows[Number(code)] : undefined) ??
    [...libraries, ...spoken].find(([words]) => words.test(detail))?.[1]
  );
}

/** Says in Korean what `error` means, whatever threw it. */
export function errorText(error: unknown): ErrorText {
  const detail = error instanceof Error ? error.message : String(error);
  return { text: knownCause(detail) ?? unknown, detail };
}
