import assert from "node:assert/strict";
import { globSync, readFileSync } from "node:fs";
import { test } from "node:test";

/** The preview's own switch stands outside the design. */
const files = globSync("src/**/*.css").filter(
  (file) => !/[\\/](tokens|scene-switch\.module)\.css$/.test(file),
);
const tokens = readFileSync("src/ui/tokens.css", "utf8");

/** Each `property: value` of a file with its line, comments removed. */
function* declarations(file) {
  const css = readFileSync(file, "utf8").replace(/\/\*[\s\S]*?\*\//g, (comment) =>
    comment.replace(/[^\n]/g, " "),
  );
  for (const match of css.matchAll(/([\w-]+)\s*:\s*([^;{}]+);/g)) {
    const line = css.slice(0, match.index).split("\n").length;
    yield { where: `${file}:${line}`, property: match[1], value: match[2].trim() };
  }
}

/** The parts of a value that stand outside every function, so arithmetic keeps its numbers. */
function plain(value) {
  let depth = 0;
  return value.split(/(\(|\)|\s+|,)/).filter((part) => {
    if (part === "(") depth++;
    if (part === ")") depth--;
    return depth === 0 && part !== ")";
  });
}

function check(name, found) {
  test(name, () => {
    const broken = [];
    for (const file of files)
      for (const declaration of declarations(file))
        if (found(declaration)) broken.push(declaration);
    assert.deepEqual(
      broken.map(({ where, property, value }) => `${where}  ${property}: ${value}`),
      [],
    );
  });
}

check(
  "colors come from tokens",
  ({ property, value }) =>
    // A function made of tokens alone, such as an avatar's hue, holds no color of its own.
    !property.startsWith("--") &&
    /#[\da-f]{3,8}\b|\b(?:rgba?|hsla?|hwb|lab|lch|oklch|oklab|color)\([^)]*\d/i.test(value),
);

check(
  "text sizes come from tokens",
  ({ property, value }) =>
    (property === "font-size" || property === "font") &&
    plain(value).some((part) => /^[\d.]+px/.test(part)),
);

check(
  "corners come from tokens",
  ({ property, value }) =>
    /^border(-[a-z]+)*-radius$/.test(property) &&
    plain(value).some((part) => /^[\d.]+px$/.test(part) && part !== "0px"),
);

/** An odd pixel is an optical correction, and anything over 32 px that is off the scale is a size. */
check(
  "padding, margins and gaps come from the scale",
  ({ property, value }) =>
    /^(scroll-)?(padding|margin|gap|row-gap|column-gap)(-|$)/.test(property) &&
    plain(value).some((part) => {
      const size = Number(part.match(/^(\d+)px$/)?.[1]);
      return size % 2 === 0 && (size <= 32 || tokens.includes(`--space-${size}:`));
    }),
);

/** Catches a misspelled step, such as `--space-18`. Names of other families belong to components. */
test("every token a file reads exists", () => {
  const known = new Set(
    Array.from(tokens.matchAll(/(?:@property\s+)?(--[\w-]+)\s*[:{]/g), (match) => match[1]),
  );
  const family = (name) => name.match(/^--[a-z]+-/)?.[0];
  const families = new Set(Array.from(known, family).filter(Boolean));
  const missing = new Set();
  for (const file of files)
    for (const match of readFileSync(file, "utf8").matchAll(/var\((--[\w-]+)/g))
      if (!known.has(match[1]) && families.has(family(match[1])))
        missing.add(`${file}  ${match[1]}`);
  assert.deepEqual([...missing], []);
});
