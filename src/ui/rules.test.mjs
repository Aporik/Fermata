import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { declarations, files } from "./stylesheets.mjs";

const styles = files("src/**/*.css").flatMap((file) =>
  Array.from(declarations(file), (declaration) => ({ file, ...declaration })),
);

/** Fails on each declaration that `broken` finds, and says what to use instead. */
function check(name, instead, broken) {
  test(name, () => {
    const found = styles
      .filter(broken)
      .map(
        ({ where, selector, property, value }) => `${where}  ${selector} { ${property}: ${value} }`,
      );
    assert.deepEqual(found, [], instead);
  });
}

/** The arguments of the function that starts at `open`, its opening parenthesis. */
function parts(value, open) {
  const found = [""];
  let depth = 0;
  for (const character of value.slice(open + 1)) {
    if (character === ")" && depth-- === 0) break;
    if (character === "(") depth++;
    if (character === "," && depth === 0) found.push("");
    else found[found.length - 1] += character;
  }
  return found.map((part) => part.trim());
}

const NEUTRAL =
  /^(0(px)?|none|[\d.]+px solid (var\(--border\)|transparent)|var\(--border\)|transparent)$/;

check(
  "no edge at the start of a box is colored",
  "Mark a state with a fill, or with an icon and a label in its tone.",
  ({ property, value }) =>
    (/^border-(left|inline(-start)?)(-color)?$/.test(property) && !NEUTRAL.test(value)) ||
    (property === "box-shadow" &&
      /inset [\d.]+px 0(px)?( 0(px)?){0,2} (?!0|var\(--border\))/.test(value)),
);

check(
  "no text is in capitals",
  "Write the text as it reads. Size and color set it apart.",
  ({ property, value }) => property === "text-transform" && value !== "none",
);

/** The gradients that do a job. One from a color to itself is a flat layer and needs no place here. */
const gradients = {
  "src/player/player.module.css .gap background": "hatches the seek track where nothing plays",
  "src/records/shots.module.css .caption background": "keeps a caption readable over its picture",
  "src/shorts/shorts-screen.module.css .title background": "keeps a title readable over its video",
  "src/ui/layout/list-page.module.css .hero &::after background":
    "keeps text readable over the cover",
  "src/ui/layout/list-page.module.css @media (width < 820px) .hero &::after background":
    "keeps text readable over the cover",
  "src/ui/tokens.css :root --backdrop": "the ground under the window's glass, from OshiArchive",
};

const placeOf = ({ file, selector, property }) => `${file} ${selector} ${property}`;

const shaded = ({ value }) =>
  Array.from(value.matchAll(/gradient(?=\()/g)).some(({ index }) => {
    const stops = parts(value, index + "gradient".length);
    return stops.length !== 2 || stops[0] !== stops[1];
  });

check(
  "no gradient decorates",
  "Use a flat token. A gradient that does a job, such as a scrim, goes on the list in this test.",
  (declaration) => shaded(declaration) && !gradients[placeOf(declaration)],
);

test("every gradient on the list is still there", () => {
  const drawn = new Set(styles.filter(shaded).map(placeOf));
  assert.deepEqual(
    Object.keys(gradients).filter((place) => !drawn.has(place)),
    [],
  );
});

check(
  "nothing glows",
  "Take a `--shadow-*` token for depth. A shadow is black or white, never a color.",
  ({ file, property, value }) => {
    if (file === "src/ui/tokens.css")
      return (
        property.startsWith("--shadow-") &&
        /#|okl|hsl|rgb\((?!0 0 0 |255 255 255 )|var\(--(?!border\))/.test(value)
      );
    if ((property === "text-shadow" && value !== "none") || /drop-shadow\(/.test(value))
      return true;
    // A ring has no blur.
    return (
      property === "box-shadow" &&
      value
        .replace(/\([^()]*\)/g, "")
        .split(",")
        .some((shadow) => {
          const blur = shadow.match(/-?[\d.]+(px)?(?=\s|$)/g)?.[2];
          return blur !== undefined && Number.parseFloat(blur) > 0;
        })
    );
  },
);

const STATE =
  /:(hover|active|focus|checked)|\[(data-(selected|checked|highlighted|current|active|open|pressed|playing|held)|aria-(selected|checked|current|pressed|expanded))[\]=]/;

check(
  "a state never changes the weight of text",
  "Another weight has another width, which moves what is beside it. Change the color, or add a fill or a mark.",
  ({ selector, property, value }) =>
    /^font(-weight|-variation-settings)?$/.test(property) &&
    value !== "inherit" &&
    STATE.test(selector),
);

const TABULAR = "Numbers and times take `font-variant-numeric: tabular-nums`.";

check(
  "no style sheet asks for a monospace font",
  TABULAR,
  ({ property, value }) =>
    /^(font|font-family|--font.*)$/.test(property) &&
    /mono|consolas|courier|menlo|cascadia/i.test(value),
);

/** What a program reads or writes, such as a command, an ID or a path. */
const literals = {
  "src/onboarding/first-run.tsx": "the ID of what an Archive holds twice",
};

test("only literal machine text is in `code`", () => {
  const found = files("src/**/*.tsx").filter((file) =>
    /<(code|pre|samp|tt)\b/.test(readFileSync(file, "utf8")),
  );
  assert.deepEqual(found, Object.keys(literals), `${TABULAR} Literal text goes on the list here.`);
});

test("no icon is a sparkle", () => {
  const found = readFileSync("src/ui/components/icon.tsx", "utf8").match(
    /.*icons\/.*(spark|shining|magic|-ai-).*/g,
  );
  assert.deepEqual(found ?? [], [], "Use an icon of what the action does.");
});
