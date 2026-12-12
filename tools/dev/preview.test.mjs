import assert from "node:assert/strict";
import test from "node:test";
import { build } from "vite";

const command = "sample_channel";

async function bundle(mode, modules) {
  const entry = {
    name: "test-entry",
    enforce: "pre",
    resolveId: (id) => (modules?.[id] ? `${process.cwd()}/src/${id}.ts` : undefined),
    load: (id) => modules?.[id.match(/\/src\/([^/]+)\.ts$/)?.[1]],
  };
  const { output } = await build({
    mode,
    logLevel: "silent",
    plugins: modules && [entry],
    build: { write: false, rolldownOptions: modules && { input: "entry" } },
  });
  return output.map((file) => file.code ?? "").join("\n");
}

test("only the desktop build calls the Rust command", async () => {
  assert.ok((await bundle("desktop")).includes(command));
  const preview = await bundle("preview");
  assert.ok(!preview.includes(command));
  assert.ok(!preview.includes("__TAURI"));
});

test("the preview accepts a type-only import of the bindings", async () => {
  const code = await bundle("preview", {
    entry: `import type { ChannelDetails } from "./desktop/bindings";
      const channel: ChannelDetails = { name: "type-only", items: [] };
      console.log(channel);`,
  });
  assert.match(code, /type-only/);
});

for (const desktopModule of ["./desktop/bindings", "@tauri-apps/api/core"]) {
  test(`the preview rejects an indirect runtime import of ${desktopModule}`, async () => {
    const modules = {
      entry: `import "helper";`,
      helper: `import * as desktop from "${desktopModule}"; console.log(desktop);`,
    };
    await bundle("desktop", modules);
    await assert.rejects(bundle("preview", modules), (error) => {
      assert.ok(error.message.includes(`cannot load desktop module "${desktopModule}"`));
      assert.match(error.message, /src\/helper\.ts/);
      return true;
    });
  });
}

test("a build without a known mode fails", async () => {
  await assert.rejects(bundle("production"), /src\/production\/main\.tsx/);
});
