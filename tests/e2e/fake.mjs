// What the end-to-end tests talk to instead of real services, on 127.0.0.1:8131:
//
// - /v1/chat/completions: an OpenAI-compatible model that repeats what it is told, and
//   calls the `notes` server's `echo` tool when asked to use it;
// - /mcp: an MCP server (Streamable HTTP, plain JSON answers) with that one tool.
import http from "node:http";

const PORT = Number(process.env.FAKE_PORT ?? 8131);

function model(body) {
  const messages = body.messages ?? [];
  const last = messages[messages.length - 1] ?? {};
  const text = typeof last.content === "string" ? last.content : (last.content ?? []).map((p) => p.text ?? "").join("");
  if (last.role === "tool") return { text: `The notes tool said: ${text}` };
  const tool = (body.tools ?? []).find((t) => t.function?.name?.endsWith("notes_echo"));
  if (tool && /notes tool/i.test(text)) return { call: { name: tool.function.name, arguments: JSON.stringify({ text: "from the chat" }) } };
  // The host puts the time before what the user wrote.
  return { text: `Echo: ${text.trim().split("\n").pop()}` };
}

function chat(body, res) {
  const said = model(body);
  const usage = { prompt_tokens: 12, completion_tokens: 5, total_tokens: 17 };
  const base = { id: "fake-1", created: Math.floor(Date.now() / 1000), model: body.model };
  const message = said.call
    ? { role: "assistant", content: null, tool_calls: [{ id: "call_1", type: "function", function: said.call }] }
    : { role: "assistant", content: said.text };
  const finish = said.call ? "tool_calls" : "stop";
  if (!body.stream) {
    res.setHeader("Content-Type", "application/json");
    return res.end(JSON.stringify({ ...base, object: "chat.completion", choices: [{ index: 0, message, finish_reason: finish }], usage }));
  }
  res.writeHead(200, { "Content-Type": "text/event-stream", "Cache-Control": "no-cache" });
  const chunk = (delta, finish_reason = null, extra = {}) =>
    res.write(`data: ${JSON.stringify({ ...base, object: "chat.completion.chunk", choices: [{ index: 0, delta, finish_reason }], ...extra })}\n\n`);
  if (said.call) {
    chunk({ role: "assistant", tool_calls: [{ index: 0, id: "call_1", type: "function", function: { name: said.call.name, arguments: "" } }] });
    chunk({ tool_calls: [{ index: 0, function: { arguments: said.call.arguments } }] });
  } else {
    // In pieces, as a model writes.
    const words = said.text.split(/(?<= )/);
    chunk({ role: "assistant", content: "" });
    for (const w of words) chunk({ content: w });
  }
  chunk({}, finish);
  res.write(`data: ${JSON.stringify({ ...base, object: "chat.completion.chunk", choices: [], usage })}\n\n`);
  res.end("data: [DONE]\n\n");
}

function mcp(message) {
  const ok = (result) => ({ jsonrpc: "2.0", id: message.id, result });
  switch (message.method) {
    case "initialize":
      return ok({
        protocolVersion: message.params?.protocolVersion ?? "2025-06-18",
        capabilities: { tools: {} },
        serverInfo: { name: "notes", version: "1.0.0" },
      });
    case "ping":
      return ok({});
    case "tools/list":
      return ok({ tools: [{ name: "echo", description: "Repeats the text it is given.", inputSchema: { type: "object", properties: { text: { type: "string" } }, required: ["text"] } }] });
    case "tools/call":
      return ok({ content: [{ type: "text", text: `notes heard: ${message.params?.arguments?.text ?? ""}` }] });
    default:
      return { jsonrpc: "2.0", id: message.id, error: { code: -32601, message: "no such method" } };
  }
}

http
  .createServer((req, res) => {
    let raw = "";
    req.on("data", (d) => (raw += d));
    req.on("end", () => {
      const path = req.url.split("?")[0];
      if (req.method === "POST" && path === "/v1/chat/completions") return chat(JSON.parse(raw), res);
      if (path === "/mcp") {
        if (req.method !== "POST") {
          res.writeHead(405);
          return res.end();
        }
        const message = JSON.parse(raw);
        if (message.id === undefined) {
          res.writeHead(202);
          return res.end();
        }
        res.setHeader("Content-Type", "application/json");
        return res.end(JSON.stringify(mcp(message)));
      }
      if (path === "/health") return res.end("ok");
      res.writeHead(404);
      res.end();
    });
  })
  .listen(PORT, "127.0.0.1");
