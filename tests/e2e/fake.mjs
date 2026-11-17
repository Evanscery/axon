// What the end-to-end tests talk to instead of real services, on 127.0.0.1:8131:
//
// - /v1/chat/completions: an OpenAI-compatible model that repeats what it is told, and
//   calls the `notes` server's `echo` tool when asked to use it;
// - /mcp: an MCP server (Streamable HTTP, plain JSON answers) with that one tool;
// - /locked/mcp: the same server behind a sign-in (OAuth 2.1 as MCP has it: metadata,
//   registration, a consent page that agrees at once, the token).
import http from "node:http";

const PORT = Number(process.env.FAKE_PORT ?? 8131);
const BASE = `http://127.0.0.1:${PORT}`;
const TOKEN = "e2e-token";

function json(res, value, status = 200) {
  res.writeHead(status, { "Content-Type": "application/json" });
  res.end(JSON.stringify(value));
}

/** The sign-in's side: true when it answered. */
function oauth(req, res, path, raw) {
  const query = new URL(req.url, BASE).searchParams;
  switch (path) {
    case "/.well-known/oauth-protected-resource/locked/mcp":
    case "/.well-known/oauth-protected-resource":
      json(res, { resource: `${BASE}/locked/mcp`, authorization_servers: [BASE] });
      return true;
    case "/.well-known/oauth-authorization-server":
      json(res, {
        issuer: BASE,
        authorization_endpoint: `${BASE}/authorize`,
        token_endpoint: `${BASE}/token`,
        registration_endpoint: `${BASE}/register`,
        response_types_supported: ["code"],
        grant_types_supported: ["authorization_code", "refresh_token"],
        code_challenge_methods_supported: ["S256"],
        token_endpoint_auth_methods_supported: ["none"],
      });
      return true;
    case "/register": {
      const body = JSON.parse(raw || "{}");
      json(res, { client_id: "axon-e2e", client_name: body.client_name, redirect_uris: body.redirect_uris }, 201);
      return true;
    }
    case "/authorize":
      res.writeHead(302, { Location: `${query.get("redirect_uri")}?code=e2e-code&state=${encodeURIComponent(query.get("state"))}` });
      res.end();
      return true;
    case "/token":
      json(res, { access_token: TOKEN, token_type: "Bearer", expires_in: 3600, refresh_token: "e2e-refresh" });
      return true;
  }
  return false;
}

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
      if (oauth(req, res, path, raw)) return;
      if (path === "/locked/mcp" && req.headers.authorization !== `Bearer ${TOKEN}`) {
        res.writeHead(401, { "WWW-Authenticate": `Bearer resource_metadata="${BASE}/.well-known/oauth-protected-resource/locked/mcp"` });
        return res.end();
      }
      if (path === "/mcp" || path === "/locked/mcp") {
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
