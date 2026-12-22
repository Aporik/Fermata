import assert from "node:assert/strict";
import test, { after } from "node:test";
import { createServer } from "vite";

const server = await createServer({
  mode: "preview",
  logLevel: "error",
  appType: "custom",
  server: { middlewareMode: true, hmr: false, ws: false },
  optimizeDeps: { noDiscovery: true },
});
after(() => server.close());

const load = (id) => server.ssrLoadModule(id);
const { createComponent, renderToStream } = await load("@solidjs/web");
const { ItemCard } = await load("/src/channels/item-card.tsx");
const { routeFromHash } = await load("/src/channels/route.ts");
const { libraryFixtures } = await load("/src/library/fixture.ts");
const { LibraryScreen } = await load("/src/library/library-screen.tsx");
const { organizeFixture } = await load("/src/organize/fixture.ts");
const { createOrganizer, Organize } = await load("/src/organize/organizer.ts");
const { TalkLine } = await load("/src/player/timeline/talk-line.tsx");
const { Videos } = await load("/src/videos/video-actions.ts");
const entries = await load("/src/player/playlist/entries.ts");
const { begin, playingEntry } = await load("/src/player/playlist/playlist.ts");

const organizer = createOrganizer({ source: () => organizeFixture("some") });
const nothing = () => undefined;
const leave = () => assert.fail("rendering opened something outside the app");
const videos = {
  downloads: { status: nothing, promotion: nothing, chat: nothing },
  live: { recording: nothing, timeline: nothing },
  hidden: { has: nothing, any: nothing, revision: nothing },
  deletion: { ask: nothing, changed: nothing },
  open: leave,
  reveal: leave,
  browse: leave,
};

/** The markup of `component`, with what the app provides around it. */
async function render(component, props) {
  return renderToStream(() =>
    createComponent(Organize, {
      value: organizer,
      get children() {
        return createComponent(Videos, {
          value: videos,
          get children() {
            return createComponent(component, props);
          },
        });
      },
    }),
  );
}

/** Where the link titled `title` leads. `undefined` where the title is no link. */
function linkOf(html, title) {
  const links = html.matchAll(/<a [^>]*href="([^"]*)"[^>]*>(.*?)<\/a>/gs);
  return [...links].find(([, , text]) => text.replace(/<[^>]*>/g, "") === title)?.[1];
}

/** Starts the context at the entry `index`, which plays where its link leads, as Watch checks. */
function open(context, index, href) {
  const state = begin(context, index, 1);
  const { kind, item, online } = routeFromHash(href);
  assert.deepEqual(
    { kind, play: { item, online } },
    { kind: "play", play: playingEntry(state).play },
  );
  return state;
}

function channelItem(id, change) {
  return {
    id,
    title: `Title ${id}`,
    published: null,
    source: { provider: "youtube", id: `v-${id}` },
    durationSeconds: 600,
    hasMedia: true,
    missingMedia: false,
    airing: null,
    broadcast: false,
    ...change,
  };
}

test("a saved channel card links to Watch and carries the channel's order", async () => {
  const items = [
    channelItem("a", { hasMedia: false }),
    channelItem("b"),
    channelItem("c", { missingMedia: true }),
  ];
  const links = [];
  for (const item of items) {
    const html = await render(ItemCard, {
      item,
      downloads: videos.downloads,
      live: videos.live,
      thumbnailUrl: () => undefined,
    });
    links.push(linkOf(html, item.title));
  }
  assert.deepEqual(links, ["#play/a/online", "#play/b", undefined]);
  const context = entries.channelContext(
    "Lumen",
    items,
    () => false,
    () => undefined,
  );
  const opened = open(context, 1, links[1]);
  assert.equal(opened.at, 1);
  assert.deepEqual(
    opened.entries.map((entry) => entry.play?.item ?? null),
    ["a", "b", null],
  );
});

test("a saved search result links to Watch and carries the results' order", async (t) => {
  // The screen keeps its list by history entry.
  globalThis.window = { navigation: { currentEntry: null } };
  t.after(() => delete globalThis.window);
  const source = libraryFixtures.library();
  const { items } = await source.search({
    scope: { text: "", channel: null, sort: "relevance", limit: 200 },
    filter: "all",
    kind: null,
    tag: null,
  });
  const html = await render(LibraryScreen, {
    source,
    channels: [],
    search: { query: "", sort: "relevance", filter: "all" },
    onChange: () => {},
  });
  const context = entries.searchContext("", items, () => undefined);
  const saved = items.findIndex((item) => item.media === "saved");
  const missing = items.find((item) => item.media === "fileMissing");
  const href = linkOf(html, items[saved].title);
  assert.equal(href, `#play/${items[saved].id}`);
  assert.equal(linkOf(html, missing.title), undefined);
  const opened = open(context, saved, href);
  assert.equal(opened.at, saved);
  assert.equal(opened.entries.length, items.length);
});

test("a segment's sentences are no native buttons, which Chromium keeps from wrapping mid-line", async () => {
  const sentences = ["First sentence.", "Second sentence."].map((text) => ({ text, seek: null }));
  const html = await render(TalkLine, {
    entry: {
      kind: "talk",
      key: "segment:1",
      start: 0,
      end: 60,
      rows: [],
      segment: { heading: "Heading", sentences },
    },
    words: [],
    hit: new Set(),
  });
  const paragraph = html.match(/<p [^>]*>(.*?)<\/p>/s)?.[1] ?? "";
  assert.equal(paragraph.match(/<span [^>]*data-slot="button"/g)?.length, 2);
  assert.doesNotMatch(paragraph, /<button/);
});
