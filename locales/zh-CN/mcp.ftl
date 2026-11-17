# MCP 服务器的工具（mcp-client）。

mcp-bad-id = “{ $id }”不能用作服务器名称：最多 20 个小写字母、数字、- 和 _。
mcp-no-way = 服务器“{ $id }”既没有地址，也没有程序。
mcp-both-ways = 服务器“{ $id }”同时填了地址和程序，请只保留一个。
mcp-bad-url = 服务器“{ $id }”的地址必须以 https:// 或 http:// 开头。
mcp-twice = 有两个服务器都叫“{ $id }”，只使用第一个。
mcp-no-programs = 这台设备上不能以程序作为服务器，请改填服务器地址。
mcp-unreachable = 无法连接：{ $error }
mcp-refused = 服务器拒绝了访问令牌。请检查令牌；如果服务需要令牌而尚未填写，请补上。
mcp-slow = 服务器没有及时回应。
mcp-list = 服务器没有列出它的工具：{ $error }
mcp-closed = 连接已断开。
mcp-call = 工具 { $tool } 出错：{ $error }
mcp-call-slow = 工具 { $tool } 在 { $seconds } 秒内没有回应。
mcp-signed-in = 已登录，Axon 正在连接该服务。
mcp-signed-in-note = 可以关闭此页面，回到 Axon。
mcp-sign-in-failed = 登录没有成功：{ $error }
