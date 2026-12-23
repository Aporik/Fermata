import type { ContentDto, PostDto, Published, RunDto } from "../desktop/bindings";
import { artwork } from "../preview/artwork";
import type { PostsSource } from "./source";

const observed = "2026-12-16T12:15:00Z";
const ago = (count: number, unit: "hour" | "day" | "week" | "month"): Published => ({
  precision: "approximate",
  ago: count,
  unit,
  observed,
});
const text = (value: string): RunDto => ({ text: value, bold: false, italic: false, link: null });

function content(fields: Partial<ContentDto>): ContentDto {
  return { body: [], attachments: [], published: null, observed, ...fields };
}

function post(id: number, fields: Partial<PostDto> & { revisions: ContentDto[] }): PostDto {
  return {
    id: `00000000-0000-4000-8000-00000000000${id}`,
    source: `Ugfixture${id}`,
    members: false,
    missing: [],
    ...fields,
  };
}

/** Made-up posts: every attachment kind, an edited post, a members-only one, and images that are pending or missing. */
const posts: PostDto[] = [
  post(1, {
    revisions: [
      content({
        published: ago(3, "hour"),
        body: [
          text("오늘 밤 9시에 "),
          { text: "겨울 노래 라이브", bold: true, italic: false, link: null },
          text("를 해요.\n신청곡은 "),
          {
            text: "#겨울신청곡",
            bold: false,
            italic: false,
            link: { kind: "hashtag", hashtag: "겨울신청곡" },
          },
          text(" 으로 남겨 주세요. "),
          {
            text: "지난 방송",
            bold: false,
            italic: true,
            link: { kind: "video", video: "video5_____" },
          },
        ],
        attachments: [
          { kind: "image", file: "0000000000000001.png" },
          { kind: "image", file: null },
          { kind: "image", file: "0000000000000009.png" },
        ],
      }),
      content({
        published: ago(1, "hour"),
        observed: "2026-12-16T10:15:00Z",
        body: [text("오늘 밤 8시에 겨울 노래 라이브를 해요.")],
        attachments: [{ kind: "image", file: "0000000000000002.png" }],
      }),
    ],
  }),
  post(2, {
    members: true,
    revisions: [
      content({
        published: ago(2, "day"),
        body: [text("회원 여러분께 먼저 보여 드리는 녹음실 사진이에요.")],
        attachments: [
          { kind: "image", file: "0000000000000003.png" },
          { kind: "image", file: "0000000000000004.png" },
          { kind: "image", file: null },
          { kind: "image", file: "0000000000000005.png" },
        ],
      }),
    ],
    missing: ["0000000000000005.png"],
  }),
  post(3, {
    revisions: [
      content({
        published: ago(5, "day"),
        body: [text("다음 커버곡은 어떤 게 좋을까요?")],
        attachments: [
          {
            kind: "poll",
            images: false,
            choices: [
              { text: "첫눈 오는 날", image: null, percentage: "48%" },
              { text: "창가의 겨울", image: null, percentage: "35%" },
              { text: "새벽 기차", image: null, percentage: "17%" },
            ],
            total: "1.2K votes",
          },
        ],
      }),
    ],
  }),
  post(4, {
    revisions: [
      content({
        published: ago(1, "week"),
        body: [
          text("새 영상 올렸어요. "),
          {
            text: "https://example.com/notes",
            bold: false,
            italic: false,
            link: { kind: "site", url: "https://example.com/notes" },
          },
        ],
        attachments: [{ kind: "video", video: "video1_____", title: "오후의 피아노 연습실" }],
      }),
    ],
  }),
  post(5, {
    revisions: [
      content({
        published: ago(2, "week"),
        body: [text("친구 채널의 소식도 함께 전해요.")],
        attachments: [
          {
            kind: "repost",
            post: "Ugfixtureoriginal",
            name: "겨울 음악실",
            body: [text("이번 주말 합동 공연 연습 중!")],
            attachments: [{ kind: "image", file: "0000000000000006.png" }],
            published: ago(3, "week"),
          },
        ],
      }),
    ],
  }),
  post(6, {
    revisions: [
      content({
        published: ago(1, "month"),
        body: [text("어떤 곡일까요?")],
        attachments: [
          {
            kind: "poll",
            images: true,
            choices: [
              { text: "A", image: "0000000000000007.png", percentage: null },
              { text: "B", image: "0000000000000008.png", percentage: null },
            ],
            total: "830 votes",
          },
          { kind: "unknown", renderer: "quizRenderer" },
        ],
      }),
    ],
  }),
  post(7, {
    revisions: [
      content({
        published: ago(2, "month"),
        attachments: [{ kind: "video", video: null, title: "This video isn't available any more" }],
      }),
    ],
  }),
];

/** The shapes of the pictures, by the number in their names. The rest are 1280 by 720. */
const shapes: Record<number, { width: number; height: number }> = {
  1: { width: 3840, height: 2160 },
  3: { width: 1080, height: 1920 },
  4: { width: 2400, height: 800 },
  7: { width: 900, height: 1200 },
  8: { width: 320, height: 320 },
  9: { width: 1500, height: 1500 },
};

/** Posts of the channel `studio`. Others have none. */
export function postsFixture(): PostsSource {
  return {
    list: async (channel, limit) => {
      await new Promise((resolve) => setTimeout(resolve, 700));
      const found = channel === "studio" ? posts : [];
      return { posts: structuredClone(found.slice(0, limit)), more: found.length > limit };
    },
    imageUrl: (_, file) => {
      const number = Number.parseInt(file, 16);
      return artwork(number + 3, shapes[number] ?? { width: 1280, height: 720 });
    },
    openImage: async () => {
      throw new Error("미리보기에서는 실제 파일을 열 수 없어요.");
    },
    item: async () => null,
    open: async () => {},
  };
}

/** How many posts `postsFixture` saved for a channel. */
export function fixturePosts(channel: string) {
  return channel === "studio" ? posts.length : 0;
}
