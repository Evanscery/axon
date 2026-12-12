# Axon — 个人助理多端应用：架构规划与初版技术选型

项目名 Axon（轴突：电位越过阈值才放电，对应"判断模型置信度越过阈值才唤起 LLM"）。目录 `~/projects/axon`，GitHub 私有仓库 `axon`。

## Context

做一个类 OpenAI dots / Meta Muse 的 LLM 个人助理，Windows + Android 优先，无服务器：没有我们自己的后端，数据只在用户设备与用户自选的推理端点之间流动。dots 和 Muse 都跑在厂商云端 VM 里，这正是要避开的形态。

痛点与对应设计：
1. 助理不会主动工作、主动的粒度不可调 → 由 Jev 判断"是否要发起一次 LLM 请求"，置信度随请求一起交给 LLM；用户收到的永远是 LLM 分析总结后的结果，不推原始邮件。
2. 隐私必须上云 → 原生支持设备内 / 自建端点推理（Qwen、Gemma 主模型，Jev 风格模型本地判断）。本地模式下通话不可用。
3. 没有通话流水线 → 沿用 hotaru-call 的低延迟 STT → LLM → TTS 链路。
4. 助理不会越用越懂用户 → 类 Hermes 的自进化：记忆、技能、唤醒策略随使用和反馈演化，配套上下文管理。

功能：邮件管理、主动推送、定时任务、AI 接打电话、一切皆插件的 agent 基建、基础 / 进阶两种模式、简洁界面 + 高度可调配置页、中英日原生多语言。

## 已确认的决策

- 判断模型：抽象成判断契约。云端模式走 Jev API（延迟低）；本地模式用 Hugging Face 上的开源 Jev 风格模型。查证结果：HF 上没有 TypeSafe 官方仓库，开源的是社区 Jev 风格模型（如 chaoliangUNSW/Jev-Style-0.8B-Decision-v3-GGUF、Jev-Style-Qwen3.5-2B-Decision-GGUF，Apache-2.0，GGUF），可与本地主模型共用 llama.cpp。具体用哪个在 P0 定，做成可配置项。
- 主动推送 = 主动唤起 LLM 分析。Jev 只决定要不要唤起，不决定推什么。
- 通话：Windows 与 Android 用不同技术栈，先保证最小可用。Windows 复用 hotaru-call 的 Pipecat 代码；Android 另起原生栈。
- Windows 构建：GitHub Actions 私有仓库（已同意新建仓库）。

## 技术选型

| 层 | 选型 | 理由 / 备注 |
|---|---|---|
| 外壳 | Tauri 2（Windows、Android；iOS / macOS / Linux 预留） | 与 NKNote 同栈，本机 Android 工具链现成（`/home/dev/toolchains/android`） |
| 界面 | Svelte 5 + Vite + TypeScript | 同 NKNote |
| 内核 | Rust（tokio），可无界面运行 | Android 前台服务里常驻占用小；IMAP 长连接、SIP、音频、本地推理都要原生。不选 Node/TS 内核：Android 后台没有可靠的 JS 运行时 |
| 插件模型 | 仿 dsh（Cordis）：条目 + 分层补丁 + ctx 服务注册 | 见下节 |
| Agent 循环 | rig-core（Rust 多供应商 + 工具调用 + 流式）；工具统一用 MCP 形状，rmcp 接第三方 MCP | P0 核查协议与 Android 编译；不过关则在 OpenAI 兼容网关上写薄循环。pi 与 Hermes 分别是 Node、Python，进不了 Android 进程，只借鉴设计 |
| 模型配置 | 沿用 hotaru-call 的 `[providers.*]` + `[models.<角色>]` 词汇（角色：chat / wake / reflect / compact / judge / call，带 fallback） | 协议首版：openai 兼容（DeepSeek、OpenRouter、Ollama、llama-server、LM Studio、vLLM 全覆盖）、anthropic、gemini |
| 设备内推理 | llama.cpp（llama-cpp-2 crate，进程内，GGUF）：Qwen3.5 小模型 / Gemma 4 E 系列 | LiteRT-LM 作为另一个 provider 预留 |
| 判断 | `judge-jev-api`（云）/ `judge-local`（Jev 风格 GGUF）/ `judge-logprobs`（任意本地模型受限解码兜底） | 同一契约 |
| 记忆与技能 | SQLite + FTS5 存会话与记忆；技能用 agentskills 格式的 Markdown 文件 | 与 pi / Hermes / Claude 的技能格式通用，社区技能可直接放进来 |
| 存储 | SQLite（rusqlite 内置）；密钥进系统密钥库（Windows 凭据管理器 / Android Keystore） | 加密复用 NKNote `crypto.rs` |
| 邮件 | async-imap（IMAP IDLE）+ lettre（SMTP）+ mail-parser | 首版通用 IMAP（应用专用密码 / XOAUTH2）。Gmail API、Graph 连接器预留；Gmail 受限 scope 要 CASA 年审，进阶模式走用户自带 OAuth client |
| 定时 | 内核 cron + 平台唤醒（Android AlarmManager 精确闹钟 + WorkManager 复活；Windows 托盘常驻 + 自启 + 补跑） | |
| 通知 | tauri-plugin-notification；Android 通知渠道按级别分 | Telegram / ntfy 等渠道插件预留 |
| Android 常驻 | 自写 Kotlin Tauri 插件：前台服务 specialUse 类型承载内核，通话时加 phoneCall + microphone | 社区 tauri-plugin-background-service 用 dataSync 类型，Android 15+ 每天限 6 小时；P0 先看能否改用 |
| 电话线路 | rsipstack（Rust SIP，两端共用）→ PCM 帧流 | 用户自备 SIP / 050 号码 + 运营商呼叫转移 |
| 通话流水线 | Windows：Pipecat Python 侧车（hotaru-call server 模块）；Android：active-call（Rust，MIT），不过关则 Kotlin 薄流水线 | 蓝牙 HFP 桥（真 SIM 号）预留，Windows API 可行性未证实 |
| 多语言 | Project Fluent（.ftl）：内核 fluent-rs，界面 @fluent/bundle，同一份文案 | 后台通知由内核发出，两端必须共用一套格式 |
| 配置页 | 每个插件用 schemars 导出 JSON Schema，界面用一个通用表单渲染器生成 | Schema 同时生成 TS 类型，单一来源 |
| 构建 | GitHub Actions：windows-latest 出安装包，Android release 与重型原生依赖也放 CI；本机只跑轻量特性的构建与测试（nice + 内存上限） | |

## 架构

```
┌─ 外壳：Tauri 2 + Svelte 5 界面（聊天 / 收件 / 任务 / 通话 / 进化记录 / 设置）─┐
│          Tauri IPC（设备上）· HTTP + WS（devserver，浏览器开发与测试）        │
├─ 内核（Rust）──────────────────────────────────────────────────────┤
│ 插件加载器 · 配置分层 · 事件总线 · 能力注册表 · 存储 · 密钥 · 出境闸       │
├─ 插件（全部功能都在这层）─────────────────────────────────────────┤
│ models-*  judge-*  mail-imap  wake  notify-*  scheduler  agent  context    │
│ memory  skills  reflect  sip  call-pipecat  audio-device  mcp-client      │
└─────────────────────────────────────────────────────────────────┘
Android：前台服务持有内核，界面可被销毁；Windows：托盘常驻。
```

插件模型（仿 dsh）：
- 插件 = 清单（id、provides / requires 能力、配置 Schema、文案包、数据出境声明）+ 实现。运行形态 `runtime`：native（Rust 编入，首版）、mcp（第三方工具）、sidecar（独立进程，Windows）；script 与外部 agent（ACP）预留。
- 配置 = 有序补丁层：内置默认包 → 向导预设 → 进化层（助理学到的）→ 用户覆盖。条目形如 `{id, name, disabled, config}`，后层按 id 覆盖，所以用户的明确设置永远压过进化结果。基础模式只动向导和标了 basic 的字段；进阶模式开放全部字段、原始补丁编辑和 dump-config。
- 模块间通讯只有两种，全部 JSON 可序列化、Schema 先行：
  - 事件：`{v, id, ts, topic, source, corr, payload}`，topic 如 `mail.received`、`wake.decided`、`schedule.fired`、`call.ended`、`feedback.given`。
  - 能力调用：`invoke(capability, args)`，形状等同 MCP 的 tools/call，所以内部工具、MCP 工具、agent 工具是同一种东西。
  - 侧车用同样的信封走 stdio JSON 行，音频走本地 WS 二进制帧。

## 关键设计

### 主动唤起（痛点 1）

```
事件（新邮件 / 来电 / 日程…）
  → 规则预筛：只做丢弃与合并，不产生任何推送
  → Jev 判断：每个事件对一组"唤醒条件"各答一题，返回选择 + 概率
  → 唤醒策略（当前关注档位的阈值）
       概率 ≥ 立即阈值        → 立刻发起一次 LLM 唤醒运行
       批量阈值 ≤ 概率 < 立即  → 进批次，到节奏点合并成一次 LLM 运行
       概率 < 批量阈值         → 只入库，不花 token，之后的运行可检索到
  → LLM 唤醒运行：拿到事件内容 + Jev 每题的选择与置信度 + 档位 + 相关记忆与技能
       分析后自己决定：通知用户（它写的结论与建议动作）/ 起草回复待确认
                      / 暂不打扰并登记新的唤醒条件 / 判定无事
```

- 用户只会看到 LLM 写的分析结果；原邮件只作为结果里可展开的引用。没有任何路径把未经 LLM 处理的内容推给用户。
- "LLM 主动"的实现：唤醒条件由 LLM 自己维护。它有两个工具——`wake.watch(条件, 过期时间)` 登记一条自然语言条件（变成 Jev 的一道题），`wake.at(时间, 意图)` 给自己约一次后续运行。用户在聊天里说"这周留意 offer 邮件"，或 LLM 处理完一封邮件觉得"对方若三天内回复要立刻处理"，都落成这两类登记。Jev 是便宜的常驻反射，执行的是 LLM 布下的条件。
- 置信度随请求传给 LLM。低置信度唤醒时提示词写明"判断模型把握不大（0.55）"，LLM 可用极短输出判定无事；这类"误唤醒"记为样本，供唤醒阈值自动校准。
- 判断契约与 Jev System One 同形：请求 `{state, questions:{name:{instructions, criteria}}}`，返回 `{choice, probabilities}`，取 `probabilities[choice]`。阈值用法照搬 hotaru-call `server/reply.py` 的 min_probability。
- 关注档位（安静 / 标准 / 关注 / 高度关注）= 两个阈值 + 批次节奏 + 每日 token 预算。档位越高阈值越低、批次越密、分析越细；预算用完自动退到只跑批次。广告多的时候，绝大多数事件停在"只入库"，零 token。
- 每次决定写入唤醒日志（题目、概率、阈值、是否唤醒、花费、LLM 结论），界面可查"为什么处理 / 没处理"。
- 定时任务是另一类触发器：时间到了直接发起 LLM 运行，不经 Jev。两者共用总线和运行器。

### 自进化（类 Hermes）

三样东西会随使用演化，全部在本机：
- 记忆（memory 插件）：一份有字数上限的用户画像和一份经验笔记，作为固定快照注入提示词；全部历史会话进 FTS5，LLM 用 `recall` 工具按需检索。
- 技能（skills 插件）：程序性记忆，Markdown 技能文件。提示词里只放名称 + 一句描述的索引，正文按需加载。LLM 完成一件多步骤的事、或被用户纠正后，可新建或修补技能（例如"给房东回信的格式与语气"）。
- 唤醒策略：阈值、发件人先验、常用唤醒条件模板。

演化怎么发生（reflect 插件）：
- 信号来源：用户纠正、对通知的反馈（点开 / 划掉 / 赞踩 / "别再为这类打扰我"）、误唤醒样本、完成的多步骤任务。
- 阈值与发件人先验的校准是纯统计，不调用 LLM。
- 需要归纳的经验（改画像、写技能）攒成批，在每日预算内跑一次低优先级的反思运行，产出若干"进化提案"。
- 提案落到配置的进化层和记忆 / 技能文件，每条带原因和证据，记入进化记录页，可逐条撤销。基础模式在安全边界内自动生效；进阶模式可开"先审后用"。
- 安全边界：进化不能改隐私模式、数据出境、去电确认、预算上限，也不能覆盖用户层的明确设置。

### 上下文管理（context 插件）

- 上下文构建器按模型角色的窗口做 token 预算（云端模型与设备内 4–8k 窗口的小模型用同一套逻辑、不同预算）。
- 固定分层顺序，稳定前缀在前以命中提示缓存：系统与人设（按语言）→ 用户画像快照 → 技能索引 →（以下易变）检索到的记忆 → 事件内容与 Jev 结论 → 对话。
- 会话隔离：聊天是持久会话；每次唤醒运行、定时运行、反思运行都是独立短会话，不污染聊天上下文，只在一份滚动的"近况纪要"里留一行结果，聊天可见。
- 进上下文前先做免费瘦身：邮件去 HTML、引用链、签名；工具结果超长则落盘，只留句柄和摘要。
- 压缩：会话超过阈值时把早期轮次总结成摘要（compact 角色，受预算约束），钉住的事实不丢。

### 隐私（痛点 2）

三种模式——云端 / 自建端点 / 设备内。插件清单声明数据出境级别（none / 用户端点 / 第三方），本地模式下内核拒绝加载第三方出境的插件。通话插件因此自动停用，界面给出说明，不靠约定。

### 通话（痛点 3）

- 线路：原生 Android 不允许第三方应用读写 SIM 通话音频，所以走应用内 SIP 客户端。来电靠运营商把 SIM 号码转移到 SIP / 050 号码，去电显示该号码。无需任何服务器。
- 契约：sip 插件把通话变成 PCM 帧流 + `call.*` 事件；流水线插件消费帧流。agent 工具 `call.place(号码, 目标, 语言)`。
- Windows：侧车 = hotaru-call 的 `server/` 流水线（Soniox → Gemini → Fish，含断句、回退、预热、停顿兜底），把浏览器 WS 传输换成接内核 PCM 帧流。
- Android：active-call 或 Kotlin 薄流水线，同一供应商链；用 androidx core-telecom 以自管理通话接入系统。
- 通话语言独立于界面语言。默认：去电前需确认、开场声明为 AI 代打（可配）、屏蔽紧急号码、转写只存本机。通话结束事件同样进入主动唤起流程，由 LLM 写通话纪要。

## 复用清单（动手前先查这里）

- NKNote `~/projects/diary-editor`：一核多壳结构；`crates/core/src/crypto.rs`；`crates/devserver`（内核以 HTTP 暴露，供浏览器开发与 Playwright 测试）；`src-tauri` 的 Android 工程与签名配置；`sync.rs` + `remote/`（多设备同步，预留）。
- hotaru-call `~/projects/hotaru-call`：`server/models.py`（build_llm / build_stt / build_classifier 的协议分发）、`server/stt.py`、`server/tts.py`、`server/reply.py`、`server/call.py`、`server/memory.py`（表格记忆，可作记忆插件参考）；`config.toml` 的配置词汇；`tests/` 的假件写法（FakeTTS、FakeClassifier、httpx.MockTransport）；`data/costs.md` 记账格式；`scripts/judge_bench.py` 的判断模型评测方法。
- watchmate `~/projects/watchmate`：`server/log_receiver.py`（手机调试日志回传）。
- dsh：`dsh --dump-config-schema` 的条目 / 补丁 Schema，以及 compaction、spill、session 这些插件的拆分方式作参照。

## 防重复造轮子的机制

- `contracts/registry.toml`：每个能力一行（id、归属插件、状态：已实现 / 预留 / 外部库）。预留项现在就写进去：sync、script 运行时、HFP 桥、Gmail / Graph、LiteRT-LM、外部 agent、额外通知渠道。
- `tools/have <关键词>`：查注册表 + 代码 + 复用清单。每个功能开工前必须跑，对应规则 a（是否已存在）、b（是否已预留）。
- CI 检查：插件清单的 provides 在注册表里唯一且存在；跨插件只能经总线 / 能力调用，禁止直接依赖彼此的内部模块。
- 文案分四个语境（2026-12-11 评审后）：源码注释与 Schema description 只给开发者，设置表单的名称和说明只取 `settings.ftl` 的 `cfg-<插件>-<路径>[-note]`，接线 / 调试字段标 `x-level = "internal"` 不绘制；给模型的文本放 `locales/<lang>/prompts/`，界面不加载；界面文案无主语、无人称；插件状态错误一律经 `ProblemNote`（`reported()`）。`tools/check-locales.mjs` 在 CI 中把关（三语键一致、复数选择器、违禁模式、裸错误渲染）。

## 实施方式

按模块做，契约先行，模块之间互不等待。

P0 存在性核查（不花 LLM 钱）：
- rig-core、rsipstack、active-call 的协议与 aarch64-android 编译；active-call 能否单独当 SIP ↔ PCM 桥。
- llama-cpp-2 的 Android 构建（CI）；Jev 风格 GGUF 候选的模型卡：提示格式、概率如何取出。
- 现成的 Tauri 前台服务插件是否可用；Fluent 两端同文案；有无可直接用的 Rust 记忆 / 技能 / 上下文压缩库。
- 结论写回注册表。任何一项不过关就换表里的备选，不停下来问。

P1 契约与骨架：建仓库与 CI（Windows + Android 两条流水线先跑通空壳）；`contracts/`（信封、清单、注册表、配置 Schema）；内核骨架（加载器、配置分层、总线、devserver）；外壳（通用配置表单、三语文案）。

模块（各自带假件测试，可任意顺序）：models → judge → context → agent（聊天 + 工具）→ mail-imap → wake → notify → scheduler → memory → skills → reflect → android-service → local-inference → sip → call-pipecat（Windows）→ audio-device（旁听与接管）。

MVP = 云端模式下，Android 与 Windows 上邮件 + 主动唤起 + 定时任务 + 聊天 + 记忆可用，中英日三语。MVP 前不做例行汇报；之后依次是技能与反思、Windows 通话、本地模式、Android 通话。

进度：MVP 已交付并通过真实模型验收（2026-11-16）。技能（skills）与反思（reflect，含设置之门 `config.get` / `config.evolve`、进化记录页）已实现。Windows 通话已实现：线路插件 `sip`（rsipstack，SIP 账号、通话记录、`call.audio` 字节流）+ 语音插件 `call-pipecat`（Rust 插件在回环 TCP 上带起 Python 侧车 `sidecars/call-pipecat`，Soniox → `models.chat` 角色 call → Fish），通话页与“电话”设置，安装包自带 uv（首次使用时下载 Python 运行环境）。尚未打过真实电话：需要 SIP 账号与 Soniox / Fish 密钥，属付费测试。本地模式已实现：插件 `models-local`（llama-cpp-4 / llama.cpp 编进应用，模型目录 Qwen3.5 0.8B/2B/4B、Gemma 4 E2B，可续传下载与 sha256 校验，空闲自动释放），`models` 的 `local` 协议把对话交给它，判断后端 `local` 用选项首 token 概率作答；设置向导“在本机运行”与设置页“本机模型”。Windows 版要求 CPU 支持 AVX2，Android 最低 9（API 28）且要求 dotprod（ARMv8.2）。许可：llama-cpp-4 MIT/Apache-2.0，llama.cpp MIT，目录里的模型均为 Apache-2.0、无需登录下载。Android 通话已实现：不另起插件，`call-pipecat` 增加 `engine = native`（Android 默认）——Soniox、`models.chat`、Fish 与轮次控制（earshot 语音检测、Soniox 断句、打断、冷场追问、失败重问、[end] 挂断）用 Rust 重写，经管道说与 Python 程序同样的 wire 消息，提示词、模型转发与线路逻辑共用；Fish 每轮一条连接并预先建好下一条。llama-cpp-4 0.12.0 在 MSVC 下不能编译，仓库内 third_party/llama-cpp-4 打补丁并以 [patch.crates-io] 引用。mcp-client 已实现：rmcp 3.10（官方 Rust SDK，Apache-2.0）客户端，Streamable HTTP 两个平台都可用，桌面版另可用 stdio 程序；每个工具在服务器在线时注册为能力 `mcp.<服务器>.<工具>`（内核新增能力族 `prefix.*` 与 `ctx.withdraw`），agent 默认放行 `mcp.*`；工具列表变化时重新列出，掉线时撤回工具、定时 ping 并退避重连；令牌放在密钥库，401/403 报“令牌被拒”；隐私模式按服务器所在位置判定（本机地址为用户端点，远端与程序为第三方）。设置页“连接的工具”。端到端测试（tests/e2e，Playwright + Chromium，对着 devserver 与本机假模型 / 假 MCP 服务器，全离线）覆盖向导、流式对话、MCP 工具在对话中被调用、切换语言、高级设置与重开对话，并入 CI；它揪出并修好了两处缺陷：对话历史显示了发给模型的时间前缀（agent 现另存用户原话 `shown`，转录与搜索用它），以及工具步骤行不刷新。高级设置的全部字段与各部件名称有了中英日三语（locales/*/settings.ftl），tools/check-locales.mjs 在 CI 中检查各语言键一致且可解析。Android 定时任务的深度休眠唤醒已实现：调度器在最近到期时间变化时发出 `schedule.next`，外壳交给 Kotlin 设 AlarmManager 精确闹钟（setExactAndAllowWhileIdle；用户未授予“准点闹钟”时退为 setAndAllowWhileIdle，设置页提示并可跳转授权）；闹钟响时 AlarmReceiver 持唤醒锁、必要时拉起服务与助手，外壳调用 `schedule.check` 立即触发到期任务并等其跑完（至多 9 分钟）再释放；重启后服务启动即重新发出 `schedule.next`。`schedule.check` 不进模型工具表（agent 默认工具由 `schedule.*` 改为明确列出 add/remove/list）。MCP 服务器登录（OAuth）已实现：服务器拒绝且用户没填令牌时状态为“需要登录”，设置页出现“登录”按钮；`mcpc.sign_in` 用 rmcp 的 auth（元数据发现、动态注册、PKCE）生成登录页，回调落在插件临时开的回环端口（桌面与手机浏览器都能回到本机），令牌存密钥库 `servers.<id>.oauth`（内核新增 `ctx.set_secret`，只能写本实例字段），过期由 rmcp 自动刷新，删除服务器时一并清除。Rust 测试与 e2e 都用离线假授权服务器走完整流程。Windows 下 llama.cpp 的 common 库引用 cpp-httplib 而 llama-cpp-sys-4 不链接它，models-local 的 build.rs 补链接；Android 构建给 bindgen 加了带 API 级别的目标（NDK 30 要求）。旁听与接管通话已实现：`call.listen` 让线路开出第二条流 `call.monitor`（双方声音混成一路、每 20 ms 一帧，另一方向是用户麦克风），`call.take` 后线路改发麦克风、不再受通话时长上限约束，语音插件见到 `taken` 即退出而不挂断；接管后用户停止旁听即挂断。新插件 `audio-device`（cpal，Windows/macOS）在通话显示为 `listening` 时取流播放，接管后才打开麦克风，8 kHz 与设备采样率之间用 audio-codec 的重采样器；`audio.state` 报告可用性与设备列表，通话页据此显示“旁听”“接管”。Android 上由外壳把手机的声音交给同一个 audio-device（phone_sound.rs → Kotlin CallAudio：通话模式播放与录音、回声消除与降噪，并经 core-telecom 把通话作为应用自管通话告诉系统：听筒/耳机/蓝牙路由、系统通话界面，在那里挂断即停止旁听；接管时前台服务加上麦克风类型，后台也能说话），原先预留的 call-android 由此取消。sip 测试用真实 SIP/RTP 走完旁听、混音、接管与语音退出，audio-device 测试用假声音系统。邮箱的浏览器登录（OAuth）已实现：账号的 `sign_in` 可为 password / microsoft / google / other，`mail.sign_in` 用 oauth2 crate（PKCE）生成登录页，浏览器回到内核新增的共用回环页 `axon_kernel::loopback`（MCP 登录也改用它），令牌存密钥库 `accounts.<id>.oauth`，到期前自动续期，以 XOAUTH2 交给 IMAP 与 SMTP；被撤销时账号状态为 `sign_in` 并在邮箱页给出“登录”按钮。添加邮箱时 Outlook/Hotmail/Live 默认走浏览器登录（Outlook 已不收密码，SMTP 改 587 STARTTLS），Gmail 默认应用专用密码、可切换。客户端 ID：构建时可内置（`AXON_MICROSOFT_CLIENT_ID`、`AXON_GOOGLE_CLIENT_ID`/`_SECRET`），否则添加邮箱时表单据 `mail.sign_ins` 直接说明并要求填写用户自己的客户端 ID（Google 另需密钥）；内置需要在微软 Entra / Google Cloud 以项目名义注册应用。推送到手机已实现（原预留的 notify-ntfy / notify-telegram，一个 crate axon-notify-push）：跟随 `notify.sent`，按用户选的最低紧急程度转发到 ntfy（JSON 发布，ntfy.sh 或自建，可带令牌）或 Telegram 机器人（sendMessage；`telegram.chats` 用 getUpdates 找到用户的会话），失败重试两次；未设置时数据出境为 none，ntfy 指向本机时为 user-endpoint（内核新增 `Egress::of_url`，MCP 共用）。设置页“推送到手机”：ntfy 自动生成难猜的随机主题，Telegram 填令牌后一键查找会话，均可发送测试。脚本插件已实现（原预留的 script-host，rquickjs / QuickJS-ng）：用户在进阶设置“脚本”一栏写 JavaScript，`axon.tool` 声明的工具成为能力 `script.<脚本>.<工具>`（agent 默认提供 `script.*`），`axon.on` 订阅事件，`axon.call` 只能调用设置里允许的能力（名称或 `memory.*` 这样的一组），被调用方看到的调用者是 `scripts:<脚本>`；每个脚本独立运行时，内存上限（默认 32 MB）和每次调用的时间上限（默认 60 秒，忙循环会被中断）；没有文件、网络、进程访问，出境为 none。多设备同步已实现（原预留的 sync，移植 NKNote 的保险库加密与哑存储）：存储为文件夹（OneDrive / Dropbox / Syncthing 保持一致的目录）或 WebDAV（Nextcloud、坚果云、NAS），除 vault.json 外全部端到端加密（Argon2id + XChaCha20-Poly1305，路径作 AAD，恢复码可重设密码）；每台设备只写自己的目录（日志 + 每 48 次快照压缩），记录按 key 以“后写者胜”收敛。参与方只需提供 `<ns>.sync_state` / `<ns>.sync_apply`（契约 `axon_contracts::sync`），现为 memory 与 skills；定时任务和邮件账户不同步（每台设备都会执行）。新设备先取保险库版本再推送本机独有内容；存储换成别的保险库时自动退出并提示重新加入。设置页“你的其他设备”。外部 agent 已实现（原预留的 external-agent）：桌面端把支持 ACP 的编程 agent（Claude Code 的 ACP 适配器、Codex、Gemini CLI `--acp`、goose、dsh 等）作为程序启动，每个成为工具 `external.<名称>`，助手把完整任务交给它并拿回回答、步骤和会话 id（可续接）。它在指定文件夹里用自己的登录和模型工作；它请求权限时按设置回答（只看 / 可改文件 / 可运行命令），被拒的步骤随回答报告；单任务超时取消，闲置关闭。ACP 协议直接实现（未用官方 crate，见 REUSE.md）。设置页高级模式“外部 agent”，带三个预设。剩余预留项的核查结论（2026-11-18，写入注册表）：Gmail / Graph 连接器暂不需要——mail-imap 已用 OAuth + XOAUTH2 走 IMAP IDLE 收 Gmail 与 Outlook，而两家的推送（Pub/Sub、Graph 订阅）都要服务器；LiteRT-LM 有官方预编译 C API（Android arm64 / Windows x64），位置定为 models-local 的第二个 Engine 而非新插件，等实机证明 GPU / NPU 比 llama.cpp 快再接；蓝牙 HFP 在 Windows 上没有给应用的免提角色，可行路线是专用 USB 蓝牙适配器 + Bumble 用户态协议栈，需要硬件。

编码：Opus 5.5（订阅上的 `claude -p --model claude-opus-5-5`）与主会话，界面由主会话写；不用 Sonnet / Haiku。联网搜索与侦察用弱模型，只取结论。

## 测试与 LLM 预算

- 默认全部离线：FakeModel（脚本化回复与工具调用）、脚本化概率的 FakeJudge、脚本化假 IMAP 服务、两个 SIP 端回环 + WAV、假 Soniox / Fish WS 服务（hotaru-call 的做法）。
- 真实 LLM 只在模块验收时调用，且必须经测试夹具：夹具读取本次预算上限，超出即中止，并追加一行到 `data/costs.md`。顺序：Claude 订阅 > DeepSeek 官方。
- 本地模型：本机只用极小 GGUF 验证绑定能加载；真实 Qwen / Gemma / Jev 风格模型只在你的实机上做一次冒烟测试。

## 验证

1. `cargo test`（内核 + 各插件，离线）与 `npm run check`。
2. devserver + Playwright：向导、配置表单、三语切换、唤醒日志页、进化记录页。
3. 唤醒回放：一批脱敏样例邮件 + 脚本化概率，核对四个档位下"立即唤醒 / 进批次 / 只入库"的分流、传给 LLM 的置信度、token 记账；断言通知内容只来自 LLM 输出。
4. 自进化回放：喂入脚本化的反馈序列，核对阈值校准结果、生成的进化提案、撤销后状态复原、安全边界内的字段不被改动。
5. 上下文：给定预算下各层的裁剪顺序、稳定前缀逐字节不变、压缩后钉住的事实仍在。
6. 本地模式：第三方出境插件被拒载，通话入口显示不可用说明。
7. Android 实机（APK 发 Telegram，日志走 watchmate 接收器）：划掉界面后前台服务仍收信并唤起；Doze 下定时任务按时触发。
8. Windows 实机（Actions 产物）：托盘常驻、自启；SIP 回环通话后再拨真实号码一次（预算内）。
9. 最终验收才做一轮真实模型的端到端：一封真实邮件 → LLM 分析后的通知；一次定时任务；一次反思运行；一通真实电话。

## 风险与未验证事项

- Jev 官方权重未找到，本地用的是社区 Jev 风格模型，校准质量需实机冒烟确认；不够好则用 judge-logprobs。
- rsipstack 的协议、active-call 与 rig-core 的 Android 编译，P0 才能定。
- 需要一个提供 SIP 账号的号码服务（日本 050 等）以及运营商呼叫转移，属于用户侧准备；真机通话测试前需要你提供账号。
- Android 厂商系统杀后台；specialUse 前台服务上不了 Play 的话走侧载发布。
- 自进化可能学偏：靠进化层可撤销、用户层优先、安全边界三道约束兜住。
- AI 代打电话的告知与录音，各地规定不同，默认开启告知。
