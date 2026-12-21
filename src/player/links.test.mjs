import assert from "node:assert/strict";
import test from "node:test";
import { linkLabel, linkParts } from "./links.ts";

const urls = (text) => linkParts(text).flatMap(({ url }) => url ?? []);

test("only http(s) addresses become links, and the text stays as written", () => {
  const text = "公式: https://example.com/a?b=1&c=2#d\nhttp://example.org 次回";
  assert.equal(
    linkParts(text)
      .map((part) => part.text)
      .join(""),
    text,
  );
  assert.deepEqual(urls(text), ["https://example.com/a?b=1&c=2#d", "http://example.org"]);
  assert.deepEqual(linkParts("Https://example.com"), [
    { text: "Https://example.com", url: "https://example.com" },
  ]);
  assert.deepEqual(linkParts("www.example.com"), [{ text: "www.example.com" }]);
  assert.deepEqual(linkParts(""), []);
});

test("text, punctuation and a closing bracket right after an address stay out of it", () => {
  for (const [text, url] of [
    ["こちら→https://example.com/shopから購入", "https://example.com/shop"],
    ["グッズ（https://example.org/shop?item=12）も", "https://example.org/shop?item=12"],
    ["Details: https://example.org/100k.", "https://example.org/100k"],
    ["(see https://example.com/x)", "https://example.com/x"],
    ["https://example.org/wiki/Foo_(bar), ok", "https://example.org/wiki/Foo_(bar)"],
  ])
    assert.deepEqual(urls(text), [url]);
});

test("an address cut short, without a host or too long stays text", () => {
  assert.deepEqual(urls("https://example.com/very/long/pa..."), []);
  assert.deepEqual(urls("https://example.com/very/long/pa…"), []);
  assert.deepEqual(urls("https:// http:///path"), []);
  assert.deepEqual(urls(`https://example.com/${"a".repeat(2100)}`), []);
});

test("a long address is shown cut after 37 characters", () => {
  const long = "https://example.com/very/long/path?with=query&and=more";
  assert.equal(linkLabel(long), `${long.slice(0, 37)}...`);
  assert.equal(linkLabel(long.slice(0, 37)), long.slice(0, 37));
});
