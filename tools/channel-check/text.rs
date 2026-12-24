//! Made-up titles, songs and speech, the same on every run.

use fermata_core::archive::Tab;

/// A word that about a third of the broadcasts have in their titles.
pub const COMMON_WORD: &str = "노래방송";
/// A word of the speech in most transcripts.
pub const SPOKEN_WORD: &str = "오늘은";
/// A word that nothing holds.
pub const ABSENT_WORD: &str = "없는낱말";

const LIVE: [&str; 6] = [
    "【歌枠】 노래방송",
    "노래방송 singing stream",
    "【雑談】 저녁 잡담",
    "【Minecraft】 건축 게임",
    "【ASMR】 귀 청소",
    "【Apex】 랭크 게임",
];
const VIDEOS: [&str; 5] = [
    "【Original Song】 오리지널곡 MV",
    "【歌ってみた】 커버",
    "하이라이트 클립",
    "브이로그",
    "공지 사항",
];
const FIRST: [&str; 20] = [
    "푸른",
    "하얀",
    "붉은",
    "작은",
    "먼",
    "깊은",
    "오래된",
    "조용한",
    "빛나는",
    "달리는",
    "잠든",
    "차가운",
    "따뜻한",
    "투명한",
    "흔들리는",
    "마지막",
    "새로운",
    "숨은",
    "느린",
    "높은",
];
const SECOND: [&str; 15] = [
    "별빛",
    "바다",
    "정원",
    "기차",
    "편지",
    "계절",
    "노을",
    "우산",
    "거울",
    "나비",
    "언덕",
    "창문",
    "파도",
    "그림자",
    "종소리",
];
const SPEECH: [&str; 24] = [
    "안녕하세요",
    "여러분",
    SPOKEN_WORD,
    "정말",
    "날씨가",
    "좋아서",
    "산책을",
    "했는데",
    "고양이를",
    "만났어요",
    "그래서",
    "다음",
    "곡은",
    "제가",
    "좋아하는",
    "노래예요",
    "채팅",
    "감사합니다",
    "게임을",
    "시작해",
    "볼게요",
    "잠깐만",
    "기다려",
    "주세요",
];

/// How many songs the setlists draw from.
pub const SONGS: u64 = 300;

/// A number that depends only on `serial` and `salt`, spread evenly (SplitMix64).
pub fn spread(serial: u64, salt: u64) -> u64 {
    let mut value = serial
        .wrapping_add(salt.wrapping_mul(0x9e37_79b9_7f4a_7c15))
        .wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

fn choose(words: &[&'static str], number: u64) -> &'static str {
    words[(number % words.len() as u64) as usize]
}

pub fn title(tab: Tab, serial: u64, channel: &str) -> String {
    let topic = spread(serial, 1);
    let topic = match tab {
        Tab::Live => choose(&LIVE, topic),
        Tab::Videos => choose(&VIDEOS, topic),
        Tab::Shorts => "짧은 영상 #shorts",
    };
    format!("{topic} {serial}번째 제목은 두 줄까지 이어질 만큼 길어요 / {channel}")
}

/// The title and artist of song `number`.
pub fn song(number: u64) -> (String, String) {
    let title = format!(
        "{} {}",
        choose(&FIRST, number),
        choose(&SECOND, number / FIRST.len() as u64)
    );
    let artist = choose(&SECOND, spread(number, 2)).to_owned() + choose(&FIRST, number % 3);
    (title, artist)
}

/// A setlist of 24 songs sung at the broadcast `serial`, one timed line each.
pub fn setlist(serial: u64) -> String {
    (0..24)
        .map(|line| {
            let (title, artist) = song(spread(serial, 100 + line) % SONGS);
            let minutes = 3 + line * 3;
            format!(
                "{}:{:02}:15 {title} / {artist}\n",
                minutes / 60,
                minutes % 60
            )
        })
        .collect()
}

/// The words of segment `index` in the transcript of the broadcast `serial`.
pub fn speech(serial: u64, index: u64) -> String {
    let words: Vec<&str> = (0..6)
        .map(|word| choose(&SPEECH, spread(serial, 1000 + index * 6 + word)))
        .collect();
    words.join(" ")
}

pub fn tag(number: u64) -> String {
    format!("벤치 태그 {number}")
}
