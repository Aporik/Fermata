import assert from "node:assert/strict";
import test from "node:test";
import { linkedVideo } from "./link.ts";

test("a link to a YouTube video gives its ID, and other text none", () => {
  for (const link of [
    "https://www.youtube.com/watch?v=abcdefghi-_&t=30s",
    "youtube.com/watch?list=PL1&v=abcdefghi-_",
    "https://youtu.be/abcdefghi-_?si=x",
    "https://m.youtube.com/live/abcdefghi-_",
    "https://www.youtube.com/shorts/abcdefghi-_/",
    "https://www.youtu.be/abcdefghi-_/",
    "https://www.youtube.com/watch/?v=abcdefghi-_",
    "https://www.youtube-nocookie.com/embed/abcdefghi-_",
  ])
    assert.equal(linkedVideo(link), "abcdefghi-_", link);
  for (const text of [
    "",
    "abcdefghi-_",
    "공연 실황",
    "https://www.youtube.com/@channel",
    "https://www.youtube.com/watch?v=short",
    "https://youtube.com.example.org/watch?v=abcdefghi-_",
    "javascript://youtube.com/watch?v=abcdefghi-_",
  ])
    assert.equal(linkedVideo(text), undefined, text);
});
