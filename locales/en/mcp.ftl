# Tools of MCP servers (mcp-client).

mcp-bad-id = “{ $id }” cannot name a server: use up to 20 lowercase letters, digits, - and _.
mcp-no-way = Server “{ $id }” has neither an address nor a program.
mcp-both-ways = Server “{ $id }” has both an address and a program; keep one.
mcp-bad-url = The address of server “{ $id }” must start with https:// or http://.
mcp-twice = There are two servers named “{ $id }”; only the first is used.
mcp-no-programs = A program cannot be a server on this device; give the server's address instead.
mcp-unreachable = Could not connect: { $error }
mcp-refused = The server refused the access token. Check it, or add one if the service needs it.
mcp-slow = The server did not answer in time.
mcp-list = The server did not list its tools: { $error }
mcp-closed = The connection was closed.
mcp-call = The tool { $tool } failed: { $error }
mcp-call-slow = The tool { $tool } did not answer within { $seconds } seconds.
mcp-signed-in = Signed in. Axon is connecting to the service.
mcp-signed-in-note = You can close this page and go back to Axon.
mcp-sign-in-failed = Signing in did not work: { $error }
