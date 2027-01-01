// The pinned Deno stands in for llama-server. Record only calls and the bound port.
const args = Deno.args;
const value = (name) => args[args.indexOf(name) + 1];
const record = (event) =>
  Deno.writeTextFileSync(new URL("events", import.meta.url), event + "\n", { append: true });
const scenario = new URL(import.meta.url).pathname.split("/").pop().split(".")[0];
if (args.includes("--list-devices")) {
  console.log("Available devices:");
  if (scenario === "enumerate") Deno.exit(1);
  if (scenario === "turns") record("list");
  const free = scenario === "low" ? 2000 : 8000;
  const card = `Vulkan0: Test (TM) (8192 MiB, ${free} MiB free)`;
  console.log("  " + (scenario === "cpu" ? "(none)" : card));
  Deno.exit();
}
const device = value("--device");
const key = Deno.env.get("LLAMA_API_KEY");
if (
  !key ||
  value("--host") !== "127.0.0.1" ||
  value("--port") !== "0" ||
  !args.includes("--offline") ||
  !args.includes("--no-ui") ||
  !args.includes("--no-agent") ||
  (device === "none" && (value("-ngl") !== "0" || Deno.env.get("VK_DRIVER_FILES") !== "NUL"))
)
  Deno.exit(1);
record(device + " " + value("--model"));
const hang = () => new Promise((resolve) => setTimeout(resolve, 60000));
let held = scenario === "line-held";
/** Resolves once the test writes `release`. Removing it needs no read permission. */
const release = async () => {
  for (;;) {
    try {
      return Deno.removeSync(new URL("release", import.meta.url));
    } catch {
      await new Promise((next) => setTimeout(next, 10));
    }
  }
};
if (scenario === "shaders") await hang();
if (scenario === "crash") Deno.exit(1);
Deno.serve(
  {
    hostname: "127.0.0.1",
    port: 0,
    onListen({ port }) {
      record(String(port));
      console.log(
        JSON.stringify({ msg: "srv  server_on_li: listening on http://127.0.0.1:" + port + "\n" }),
      );
    },
  },
  async (request) => {
    if (request.headers.get("Authorization") !== "Bearer " + key)
      return new Response("", { status: 401 });
    const path = new URL(request.url).pathname;
    if (path === "/props") {
      if (scenario === "turns") record("loaded");
      return Response.json({
        build_info: scenario === "version" ? "b1-0000000" : Deno.env.get("FAKE_BUILD"),
        default_generation_settings: {
          n_ctx: scenario === "short-context" ? 128 : Number(value("--ctx-size")),
        },
      });
    }
    const data = await request.json();
    if (path === "/v1/embeddings") {
      if (!args.includes("--embedding") || value("--pooling") !== "mean")
        return new Response("", { status: 501 });
      record("embed " + device + " " + data.input.length + " " + data.input[0]);
      if (scenario === "embed-dead" || (scenario === "embed-crash" && device === "Vulkan0"))
        Deno.exit(1);
      if (scenario === "embed-hang") await hang();
      // The order of the answers says nothing, so they come backwards.
      const vectors = data.input.map((text, index) => ({ index, embedding: [text.length, 1.5] }));
      if (scenario === "embed-short") vectors.pop();
      return Response.json({ data: vectors.reverse() });
    }
    // A line to translate, or a name to read.
    if (path === "/completion") {
      const text = data.prompt.split("\n\n").pop().replace(/<[^<]*>$/, "");
      record("line " + device + " " + text);
      if (scenario === "line-dead" || (scenario === "line-crash" && device === "Vulkan0"))
        Deno.exit(1);
      if (scenario === "line-hang") await hang();
      if (held) {
        held = false;
        await release();
      }
      if (scenario === "line-long") return new Response("", { status: 400 });
      if (scenario === "line-malformed") return new Response("{");
      const reads = data.prompt.includes("into English");
      return Response.json({
        stop: true,
        stop_type: "eos",
        truncated: false,
        content: reads
          ? "Nice to meet you, I'm Sora."
          : ["번역이에요", ...(text.match(/[0-9]+/g) ?? [])].join(" "),
      });
    }
    return new Response("", { status: 400 });
  },
);
