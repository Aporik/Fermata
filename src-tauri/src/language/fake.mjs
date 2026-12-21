// The pinned Deno stands in for llama-server. Record only calls and the bound port.
const args = Deno.args;
const value = (name) => args[args.indexOf(name) + 1];
const record = (event) =>
  Deno.writeTextFileSync(new URL("events", import.meta.url), event + "\n", { append: true });
const scenario = new URL(import.meta.url).pathname.split("/").pop().split(".")[0];
if (args.includes("--list-devices")) {
  console.log("Available devices:");
  if (scenario === "enumerate") Deno.exit(1);
  console.log("  " + (scenario === "cpu" ? "(none)" : "Vulkan0: Test (TM) (8192 MiB, 8000 MiB free)"));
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
    if (path === "/props")
      return Response.json({
        build_info: scenario === "version" ? "b1-0000000" : Deno.env.get("FAKE_BUILD"),
        default_generation_settings: { n_ctx: Number(value("--ctx-size")) },
      });
    const data = await request.json();
    if (path === "/tokenize") return Response.json({ tokens: [1, 2] });
    if (path === "/completion" && data.json_schema?.type === "object") {
      if (scenario === "child-failure") {
        console.error("private-child", data.prompt);
        Deno.exit(1);
      }
      const overview = "overview" in data.json_schema.properties;
      record((overview ? "overview " : "segment ") + device);
      if (scenario === "overview" && overview && device === "Vulkan0") Deno.exit(1);
      const sentence = { first: 1, last: scenario === "invalid" ? 99 : 1, text: "private-문장" };
      const reply = overview
        ? { overview: ["private-가", "private-나"], topics: [{ label: "private-주제", segments: [1] }] }
        : { sentences: [sentence], keywords: ["private-제목"] };
      return Response.json({
        stop: true,
        stop_type: "eos",
        truncated: false,
        tokens_predicted: 8,
        content: JSON.stringify(reply),
      });
    }
    if (path !== "/completion" || !data.json_schema || data.n_predict !== 32)
      return new Response("", { status: 400 });
    record(data.prompt);
    if (scenario === "merge" && device === "Vulkan0" && data.prompt === "merge2") Deno.exit(1);
    if (scenario === "hang") await hang();
    if (scenario === "malformed") return new Response("{");
    return Response.json({
      stop: true,
      stop_type: scenario === "limit" ? "limit" : "eos",
      truncated: false,
      tokens_predicted: scenario === "cap" ? 32 : 4,
      content: scenario === "reject" ? "{" : JSON.stringify(device),
    });
  },
);
