# Axon 用户视角对抗性评审与语境泄露专项调查（2026-12-11）

- **评审对象**：`axon` 仓库（分支 `local`，提交 `57ea196`）
- **评审范围**：完整用户路径（向导 → 对话 → 动态 → 任务 → 通话 → 设置）、三语文案（`locales/{zh-CN,en,ja}/*.ftl`）、前端视图（`ui/src/views/*.svelte`）与后端 Schema / 报错链路（`plugins/*/src/`、`crates/host/`）。
- **核心目标**：
  1. 回答产品级拷问：真痛点是什么？为什么选 Axon？为什么不选竞品？哪些地方现在完全不能用？
  2. 专项深挖**语境泄露（Context Leakage）**与 AI 文案问题，定位根因并给出可直接落地的清洗与防呆方案。

---

## 一、产品定位与竞品对抗拷问

### 1. 痛点真伪拆解

| 宣称痛点 | 真实含金量 | 用户视角评估 |
|---|---|---|
| **1. 信息过载，怕漏重要邮件** | **强刚需** | 传统规则拦不住“像通知实为催款/deadline”的邮件。“先读完、筛一遍、只推结论和建议动作”切中要害。 |
| **2. 隐私不想交给云端 Agent 平台** | **精准刚需** | 不设官方后端、密钥只存本机、可自选端点或离线跑模型，对隐私敏感者和开发者有明确吸引力。 |
| **3. AI 代打/接电话** | **半真痛点（被门槛吞噬）** | 订座、改预约、打客服确实痛，但用户要的是“点一下能打”，不是自己去配 SIP 账号 + 运营商呼叫转移 + Soniox + Fish Audio 四个独立服务。 |
| **4. 越用越懂你的自进化** | **过早承诺** | 多数用户前 3 天连邮箱、模型和后台保活还没配顺，根本活不到“攒够样本触发阈值微调”的阶段；前期铺陈“反思/进化/技能”反而增加理解成本。 |

### 2. 为什么选 Axon vs 为什么转身选竞品

| 对比竞品 | 选择 Axon 的理由 | 转向竞品的致命理由 |
|---|---|---|
| **ChatGPT / Claude 官方 App** | 官方 App 不会主动盯邮箱、不会定时后台跑任务、也不能接本地 MCP / 外部编程助手。 | 官方 App **零配置开箱即用**，支持 Markdown、图片、联网与语音；Axon 聊天回复连 **Markdown 都不渲染**。 |
| **Gmail / Outlook / 系统级 AI** | 大厂只服务自家生态且数据全在云端；Axon 跨邮箱、可换任意模型、可本机推理、可扩展脚本。 | 大厂**零配置**、免费或含在现有订阅中、系统级推送通道（FCM/APNs）几乎不漏；Axon 在 Android 上面临厂商杀后台风险。 |
| **自托管 Agent（n8n / 开源框架）** | Axon 是单个原生双端 App（Windows + Android），免 VPS、免 Docker，自带端到端加密同步。 | 极客嫌 Axon 生态和交互偏素；小白面对 API Key、IMAP 授权码、cron、WebDAV、SIP 一样被劝退。 |

**核心判断**：Axon 当前卡在尴尬的中间态——对普通用户像极客配置台，对极客又像半成品外壳。真正立得住的杀手锏是**“零官方后端的个人情报官（邮件筛选 + 定时任务 + 隐私可控）”**，应把这套核心体验打磨到无可挑剔，再渐进暴露高阶能力。

---

## 二、当前“完全不能用”或一用就劝退的致命断点

### C1. 聊天页不渲染 Markdown，日常对话体验不可用
- **位置**：`ui/src/views/Chat.svelte:133`（`<p>{line.text}</p>` + `white-space: pre-wrap`）
- **表现**：主流 LLM 输出普遍带 `**加粗**`、`### 标题`、无序列表、表格、代码块，界面原样显示成满屏符号。同时缺少单条复制、附件/图片输入、删除历史会话。

### C2. 首屏向导选“在本机运行”必撞红框死胡同
- **位置**：`ui/src/views/Setup.svelte:64`、`locales/zh-CN/ui.ftl:40`
- **表现**：提示文案明确引导“现在就可以开始，下载完成后 Axon 才能回答”，但点击“开始使用”后 `Setup.svelte` 立即执行 `check()`（调用 `models.check`）；模型尚未下载完成，必然报错“测试没通过。服务出错了。”，直接把首次用户拦死在向导里。

### C3. Outlook / Microsoft 365 在未注入内置 Client ID 时彻底不可用
- **位置**：`plugins/mail-imap/src/oauth.rs:55`、`locales/zh-CN/mail.ftl:4`
- **表现**：Outlook 已停用密码登录，向导默认走浏览器 OAuth；若构建未注入 `AXON_MICROSOFT_CLIENT_ID`，点击登录直接要求普通用户去高级设置填自己的开发者客户端 ID，实际等于不可用。

### C4. AI 通话配置链路过长且未经过真实通话验证
- **位置**：`ui/src/App.svelte:16`、`ui/src/views/Calls.svelte`、`docs/PLAN.md:158`
- **表现**：需用户自备 LLM + SIP 线路 + Soniox + Fish Audio 四个独立账号及运营商呼叫转移，且截至目前尚未完成真实通话实测。

### C5. 定时任务不支持编辑，修改只能删了重建
- **位置**：`ui/src/views/Tasks.svelte:145-152`
- **表现**：任务条目仅有“暂停/恢复”和“删除”，无法修改时间、规则或提示词。

### C6. 设置页为 16 屏单列长卷，高频功能被淹没且无锚点跳转
- **位置**：`ui/src/views/Settings.svelte:89-318`、`Attention.svelte:39, 45`、`ProblemNote.svelte:13`、`Calls.svelte:131`
- **表现**：语言、人设、花费、邮箱、同步、推送、MCP、脚本、外部助手、记忆、电话、技能、进化记录、模型、本机模型、隐私、后台权限、进阶设置全部平铺在一页。且全站所有“去设置 / 查看用量 / 电话设置”按钮都只执行 `app.tab = "settings"`，点击后一律落到页面最顶部的“语言”区，用户需手动翻越十几屏寻找目标项。

### C7（架构级隐患）. 任意细微设置变更（含点“屏蔽发件人”）都会全量重启整个内核
- **位置**：`ui/src/lib/senders.ts:10` → `crates/host/src/lib.rs:455` → `crates/kernel/src/kernel.rs:316-319`
- **根因**：`kernel.restart()` 的实现是无差别 `self.stop().await; self.start(layers).await`。
- **实际后果**：用户在动态页随手点一下屏蔽发件人、在设置页改一个字的“当前关注重点”（失焦即保存）、或切换界面语言，都会**瞬间停掉并重启全部 20 个插件**——正在进行的 SIP 电话与语音侧车被掐断、下载中的数 GB 本机模型中断、所有 IMAP 长连接断开重连、MCP 与外部编程助手进程和会话全部被杀。

### C8. 动态正文同样不渲染 Markdown，且操作状态切 Tab 即“失忆”
- **位置**：`ui/src/views/Briefs.svelte:40, 176, 226-236`
- **表现**：
  1. `brief.body` 与聊天页一样使用纯文本 `<p class="body">{brief.body}</p>`，`prompt-batch` 生成的列表/加粗汇总直接显示为原始 Markdown 符号。
  2. 草稿发送/丢弃、去电拨出/取消后的状态 `acted` 仅存在前端组件内存中；切换 Tab 再切回“动态”页后按钮重新恢复为“查看回信草稿”，点开才提示“草稿已发送或丢弃”。

### C9. 关键表单与危险操作缺口（样式断裂 / 恢复码无复制 / 删除保护割裂）
- **样式漏项**：`ui/src/app.css:92` 的输入框选择器遗漏 `input[type="url"]`，导致 `Sync.svelte:137`（WebDAV 地址）和 `McpServers.svelte:139`（MCP 地址）完全失去统一样式，退化为原生丑框。
- **恢复码无复制按钮**：`Sync.svelte:114` 强调恢复码“不会再次显示”，却未提供“复制”按钮，手机 WebView 长按选中极易误触丢失。
- **危险操作保护割裂**：仅邮箱移除和同步退出接入了 `Confirm.svelte`；**移除电话线路**（`Phone.svelte:178`，直接清掉 SIP 账号与密码）、删除 MCP（`McpServers.svelte:124`）、删除脚本（`Scripts.svelte:111`）、删除外部助手（`Externals.svelte:160`）全部是一键即删、无确认、无撤销。
- **全局报错被静默吞噬**：`ui/src/lib/app.svelte.ts:76` 任意组件调用 `attempt()` 都会在首行执行 `app.error = null`，导致上一条操作失败的顶部报错条被随后的列表刷新/页面切换瞬间抹掉。
- **路径输入无选择器**：`Sync.svelte:131`、`Externals.svelte:125` 要求用户手打绝对目录路径（如 `C:\Users\…`），缺少原生文件夹选择。

---

## 三、语境泄露（Context Leakage）深度专项调查

**定义**：本应只存在于**源码注释、架构设计、开发调试环境、或模型系统提示词（Prompt）**中的信息、术语、标识符和第三人称视角，未经隔离直接渗透到面向最终用户的界面中。

本次调查共定位出 **5 条系统级泄露链路**。

### 链路 1（最严重 / 结构性源头）：Rust 源码 `///` 注释直通 UI
- **根因机制**：
  1. 各插件配置结构体使用 `schemars::JsonSchema`，Rust 源码里的 `///` 开发者注释被自动序列化进 `config_schema.description`。
  2. `ui/src/views/SchemaForm.svelte:57-60` 的渲染逻辑为：
     ```ts
     const note = (at: string[], s: any): string | undefined => {
       const key = `cfg-${plugin.name}-${at.join("-")}-note`;
       return (locale() !== "en" ? maybe(key) : null) ?? s.description ?? maybe(key) ?? undefined;
     };
     ```
     **英文界面甚至优先渲染 Rust 源码注释 `s.description` 而忽略 `settings.ftl`！** 非英文界面只要漏翻，同样直接裸吐源码注释；且现有的中/日 `settings.ftl` 基本是对源码注释的机械直译。
- **典型泄露实锤**：
  1. **开发调试指令直接泄露（中/日/英三语全线中枪）**：
     - `locales/zh-CN/settings.ftl:314`：`cfg-call-pipecat-start-note = 启动语音程序。开发时手动启动则关闭。`
     - `locales/ja/settings.ftl:314`：`音声プログラムを起動します。開発で手動で起動するときはオフ。`
     - 英文端直接透出 Rust 注释 `Start the voice program. Turn off when starting it by hand in development.`
  2. **给代码维护者的注释与数学记号泄露（三语）**：
     - `plugins/wake/src/config.rs:28`：`/// Added to P(now) for senders containing the key. Learned from feedback; kept small.`
     - `locales/zh-CN/settings.ftl:178`：`对包含该关键字的发件人加到 P(现在) 上的值。从反馈中学到，保持很小。`
     - `locales/ja/settings.ftl:178`：`キーを含む差出人の P(いま) に足す値。反応から学び、小さく保ちます。`
  3. **底层系统/架构实现细节泄露**：
     - `locales/zh-CN/settings.ftl:113`：`模型一次看到的工具结果字符数，其余可通过句柄读取。`（日文亦直译为 `ハンドル`）
     - `locales/zh-CN/settings.ftl:67`：`为提示词添加一段内容的能力。stable 段很少变化，放在缓存部分；其他段每轮附上。`
     - `locales/zh-CN/settings.ftl:55-57`：把一句 Rust 注释用 `……` 硬拆成两个字段说明（`……把旧的轮次折叠成摘要……` / `……压缩到这个比例。`）。
  4. **内部 System Prompt 原文直接暴露在设置输入框**：
     - `plugins/wake/src/config.rs:74-78`：`cfg-wake-question` 默认值是整段写给判断模型的英文指令（`"You screen what arrives for a personal assistant..."`），直接暴露在表单里。
  5. **未做“开发者专用字段”过滤**：
     - `call-pipecat.start`、`call-pipecat.uv`、`call-pipecat.command`、`call-pipecat.token`、`call-pipecat.port`、`context.sections`、`agent.only`、`wake.sources` 等属于内部接线或本地调试开关，不应暴露在用户表单中（或至少应收进独立的“开发者/调试”开关，不与常规高级设置混放）。

### 链路 2：内部 ID、插件名与代码路径直接渲染在常规 UI 中
用户在正常使用（甚至**未开启高级模式**）时，就会看到大量程序内部标识：

| 位置 | 泄露内容 | 真实用户看到的画面 |
|---|---|---|
| `ui/src/views/Settings.svelte:206` | `{service?.provider}` | 选“其他服务或自己的服务器”后，页面显示 **`own qwen3.5:4b`** |
| `ui/src/views/Attention.svelte:38` | `t("health-title", { service: b.provider })` | 顶部红框报错：**`Axon 用不了 own。`** / **`Axon 用不了 anthropic。`** |
| `ui/src/views/Chat.svelte:106` | `t("health-title", { service: broken[0].provider })` | 聊天出错时显示：**`Axon 用不了 own。`** |
| `ui/src/views/Spend.svelte:78` | `<span class="small muted">{line.provider}</span>` | 用量表格里赫然写着 `own`、`device` |
| `ui/src/views/DraftCard.svelte:70` | `<dd>{draft.account} · {time(draft.ts)}</dd>` | 草稿“从”一栏显示内部 ID（如 `example2`），而非邮箱地址 |
| `locales/{zh-CN,en,ja}/ui.ftl` (`spend-no-price`) | `models → prices` | 三语全部硬编码英文内部路径 `models → prices`，但中文高级设置里叫“模型网关 → 价格”，用户根本找不到 |
| `locales/{zh-CN,en,ja}/voice.ftl` (`voice-no-keys`) | `设置的“通话语音”` / `Phone voice` / `通話の音声` | 指向了高级设置里的插件名 `part-call-pipecat`，但常规设置页里的栏名叫 **“电话”**（`settings-phone`），导航路径完全错误 |
| `locales/{zh-CN,en,ja}/voice.ftl` (`voice-not-here`) | `这台设备上的通话不由此插件发声。` | 向最终用户直接暴露“插件”内部架构概念 |
| `locales/zh-CN/ui.ftl:459, 548` | `external.<名称>` / `每个工具名前都会带上这个短名称` | 暴露内部能力命名空间前缀规则 |

### 链路 3：面向 LLM 的文案（Model-Facing）与面向用户的文案（User-Facing）混居，导致第三人称“精分”
多个 `.ftl` 文件（`sip.ftl`、`voice.ftl`、`memory.ftl`、`skills.ftl`、`reflect.ftl`）同时存放**给模型看的指令/工具返回值**和**给用户看的界面提示**，没有任何命名空间或文件隔离：
- `locales/zh-CN/sip.ftl:1`：`还没有设置电话线路。需要用户先在设置里添加电话服务账号。`（写给 LLM 的第三人称提示，一旦被 UI 透出，用户会看到应用在第三人称谈论自己）
- `locales/zh-CN/sip.ftl:3`：`助手不会拨打 { $number }，这通电话需要用户本人来打。`
- `locales/zh-CN/sip.ftl:5`：`电话要等用户确认后才会拨出，现在正等待确认。`
- `locales/zh-CN/reflect.ftl:25`：`请说明原因，用户看到的就是这句话。`
- `locales/zh-CN/reflect.ftl:41`：`这件事最近已经问过用户，对方拒绝了，或者还没有答复。先放下。`

**风险**：只要前端或任何通知路径把工具错误原样展示给用户，用户就会看到“请说明原因，用户看到的就是这句话”这类穿帮文本。

### 链路 4：11 处视图绕过 `ProblemNote` 直接裸吐 Rust/系统英文底层错误
尽管项目已引入 `ui/src/lib/problem.ts` 和 `ProblemNote.svelte` 做本地化错误映射，但以下位置仍直接把底层字符串渲染在屏幕上：
1. `ui/src/views/Settings.svelte:293`：`{p.error ?? p.detail}`
2. `ui/src/views/Calls.svelte:103-104, 185, 221`：`line.error`、`line.voice_error`、`audio.error`、`c.error`
3. `ui/src/views/Phone.svelte:89, 94`：`line.error`、`line.voice_error`
4. `ui/src/views/McpServers.svelte:113`：`{st.error}`
5. `ui/src/views/Externals.svelte:156`：`{st.error}`
6. `ui/src/views/Scripts.svelte:106`：`{st.error}`
7. `ui/src/views/OnDevice.svelte:67, 100`：`{models[0]?.error}`、`{m.error}`
8. `ui/src/views/Evolution.svelte:58`：`{p.error}`

同时 `ui/src/lib/problem.ts:20-28` 仅覆盖了 7 条英文正则匹配，其余所有插件错误在非“详情”视图下都会退化成无操作指引的“操作未完成”。

### 链路 5：自证式开发叙事与冗余说教文案
大量界面文案带有明显的“开发者在向评审解释设计理念”的口吻，而不是帮用户 1 秒完成决策：
- `ui.ftl:285`：`每个部件的每一项设置，按存储的原样显示。` → 像设计说明书自白。
- `ui.ftl:34`：`保存在本机的密钥库里，不会写进任何设置文件。` → 普通用户不关心什么叫“设置文件”，只关心“仅保存在本机，不会上传”。
- `ui.ftl:62`：`改好上面的内容后再点一次；测试只花几个 token。` → 主动制造 token 计费焦虑。
- `ui.ftl:133`：`（判断需要马上看的可能性 { $p }%）` → 把分类器后验概率生硬直译给用户，应简为 `紧急度 { $p }%`。

---

## 四、展示类文本“去人称化 / 去对话化”专项审计

### 核心原则（含初版评审自我纠偏）
界面文案（标题、空状态、按钮、开关、状态标签、提示条、表单说明）属于**展示类文本（UI Microcopy）**，而非聊天对话。
- **反面教材**：即使是精简后的 `“暂无新动态。有重要消息时，Axon 会整理结论发到这里。”`，依然带着明显的**主语（Axon）+ 对话人称感（像 AI 在向人类介绍自己）**。
- **正确范式**：成熟软件的展示类文本应**无主语、无拟人、无角色扮演、无客服安抚**，采用中性名词短语或动宾结构，让用户 0.5 秒扫读即可识别状态与动作。

经统计，仅 `locales/zh-CN/ui.ftl` 单文件就充斥着 **35+ 处“Axon / 它”作主语**、**80+ 处“你 / 我”人称代词**，且 `en/ui.ftl`、`ja/ui.ftl` 呈现完全一致的句式（说明根源在于 LLM 编写英文源文案时天然滑入了“拟人叙述者”语态）。共归类出 **6 类人称感重灾区**：

### 1. 产品名/“它”作主语的自我叙述（应彻底去主语）
| Key | 当前文案（人称/拟人感） | 无主语展示版 |
|---|---|---|
| `setup-title` | `选一个模型，作为 Axon 的大脑` | `选择模型服务` |
| `setup-lead` | `Axon 没有自己的服务器。你的邮件和对话只在这台设备和你在这里选的模型服务之间往来。` | `无官方服务器，数据仅在本机与所选模型服务间传输。` |
| `briefs-empty` | `暂时没有要告诉你的事。有值得你留意的内容到达时，Axon 会先读完，再在这里告诉你它意味着什么、建议怎么做。` | `暂无动态`（或辅助小字：`重要邮件摘要与任务结果将显示于此`） |
| `tasks-what-note` | `到时间后 Axon 会自己执行，并把结果发到“动态”里。` | `到期自动执行，结果输出至“动态”。` |
| `health-title` | `Axon 用不了 { $service }。` | `{ $service } 不可用` |
| `settings-name` | `它的名字` | `助手名称` |
| `mail-none` | `还没有邮箱。连接之后，Axon 就开始阅读新到的邮件。` | `未连接邮箱` |
| `activity-why-watch` | `符合 Axon 正在关注的一件事。` | `命中关注条件` |
| `activity-why-rule-blocked` | `你让 Axon 别再提这个发件人。` | `发件人已屏蔽` |
| `activity-why-below` | `判断为不重要，没有打扰你。` | `重要度低于阈值` |
| `activity-why-budget` | `今天的额度已用完，放进汇总。` | `超出当日额度，已转入汇总` |
| `activity-why-rule-bulk` | `群发或订阅邮件，不花模型判断，直接存下。` | `群发/订阅邮件（跳过模型）` |

### 2. 第一人称“我”按钮与开关（强行替用户演戏）
| Key | 当前文案 | 无主语展示版 |
|---|---|---|
| `sync-forgot` / `sync-remembered` | `我忘了密码` / `我记得密码` | `忘记密码` / `使用密码` |
| `sync-recovery-kept` | `我已保存` | `已保存` |
| `evolution-review` | `改动之前先问我` | `变更前需确认` |
| `phone-confirm` | `Axon 每次要打电话前先问我` | `去电前确认` |
| `push-find-chat` | `查找我的会话` | `获取会话` |
| `push-least-urgent` | `只推送需要我立刻处理的` | `仅紧急` |
| `briefs-mute` | `这类事别再告诉我` | `屏蔽发件人`（非邮件：`减少同类提醒`） |
| `setup-own` | `其他服务或自己的服务器` | `自定义服务` |
| `cfg-judge-mine` | `这是我自己的服务器` | `自建服务器` |

### 3. 口语化聊天腔按钮（不像软件控件）
| Key | 当前文案 | 标准控件版 |
|---|---|---|
| `evolution-reject` | `不要`（与 `同意` 并排极违和） | `拒绝` |
| `briefs-call-drop` / `calls-drop` | `不打了` | `取消拨打` |
| `briefs-dropped` | `不打了` | `已取消` |
| `activity-unwatch` | `不用关注了` | `取消关注` |
| `activity-title` | `看看 Axon 跳过了什么` | `过滤日志与关注列表` |
| `memory-forget` | `忘掉` | `删除` |
| `check-anyway` | `先这样，仍然使用` | `忽略并继续` |
| `calls-answer` | `让 Axon 接听` | `AI 接听` |

### 4. AI 客服式安抚与口语失败文案
| Key | 当前文案 | 客观状态版 |
|---|---|---|
| `problem-contract` / `problem-json` | `Axon 内部出了问题。这不是你的操作造成的。` | `应用内部错误` |
| `briefs-muted-fewer` | `记下了：这类事会逐渐少推。` | `已记录，将降低此类提醒频率` |
| `briefs-muted-sender` | `以后来自 { $sender } 的邮件不再告诉你，只存下。` | `已屏蔽 { $sender }（新邮件仅归档）` |
| `tasks-failed` | `{ $time } 没办成。` | `{ $time } 执行失败` |
| `attention-undone` | `有 { $n } 个任务没办成。` | `{ $n } 个任务执行失败` |
| `chat-hello` | `有什么要我做的？` | `开始对话`（辅助：`查询邮件、起草回复或安排定时任务`） |

### 5. 拟人化栏目名（牺牲扫读效率）
| Key | 当前文案 | 标准功能名 |
|---|---|---|
| `settings-sync` | `你的其他设备` | `多设备同步` |
| `settings-memory` | `Axon 对你的了解` | `记忆` |
| `memory-profile` / `memory-notes` | `关于你` / `替你办事的经验` | `用户画像` / `执行经验` |
| `settings-skills` | `Axon 替你办事的方法` | `技能` |
| `settings-evolution` | `Axon 对自己做法的调整` | `自动调整记录` |
| `settings-focus` | `你眼下最在意的事` | `当前关注重点` |
| `settings-instructions` | `你的长期要求` | `长期指示` |
| `drafts-waiting` | `{ $count } 封草稿等你确认` | `待确认草稿（{ $count }）` |
| `calls-waiting` | `等你确认` | `待确认去电` |

### 6. 过程步骤与状态标签写成叙事小作文
- **对话工具步骤（`step-*`，多个拼接展示）**：
  - 当前：`翻了以前的对话 · 读了一封邮件 · 写了一份回信草稿 · 记下了一件关于你的事 · 请外部助手帮了忙`
  - 改为无主语动宾短语：**`检索历史对话 · 读取邮件 · 生成回信草稿 · 更新记忆 · 调用外部助手`**
- **过滤日志状态标签（`activity-*`）**：
  - 当前：`已告诉你` / `看过，没打扰你` / `只存下` / `（判断需要马上看的可能性 { $p }%）`
  - 改为中性状态标签：**`已推送`** / **`已阅（未推送）`** / **`仅归档`** / **`紧急度 { $p }%`**
- **确认弹窗文案去叙事化**：
  - `mail-remove-ask`：`移除 { $address }？将清除本机授权并停止收信，不影响原邮箱数据。`
  - `sync-leave-ask`：`退出当前同步保险库？本地数据保留，后续可用密码重新加入。`
  - `sync-off-ask`：`关闭同步？将清除本机存储配置与服务器密码，远端保险库不受影响。`

---

## 五、翻译腔与跨语言术语打架明细

### 1. 明显英文直译腔
| 位置 | 原文 | 英文直译来源 | 无主语标准版 |
|---|---|---|---|
| `settings.ftl:11` | `遇到可能过去的失败（限流、超时）时再试的次数` | transient failure | `限流、超时等临时错误的重试次数` |
| `settings.ftl:202, 204, 274` | `交出最新的这么多封已有邮件` / `交出的正文长度` / `再交出` | hand over | `首次同步旧邮件数` / `读取正文长度上限` / `结束前缓冲时长` |
| `ui.ftl:359` | `立即梳理你的异议和近期的工作` | objections | `立即根据近期反馈生成调整（消耗模型额度）` |
| `ui.ftl:285`, `settings.ftl:394` | `部件` | part | `模块` |
| `ui.ftl:331` | `，已照做 { $count } 次` | followed | ` · 已调用 { $count } 次` |
| `ui.ftl:370` | `通话里的语音只知道这段话和 Axon 对你的了解` | the voice on the call | `通话仅读取此处填写事项与用户画像，请补充完整细节。` |
| `settings.ftl:55-57` | `……把旧的轮次折叠成摘要……` / `……压缩到这个比例。` | 拆句注释 | `触发压缩占比` / `压缩目标占比` |

### 2. 跨文件 / 跨语言术语打架
- **中文“动态”出现 4 个词**：`动态`（`ui.ftl:14`）、`简报`（`shell.ftl:8`）、`汇总`（`ui.ftl:46`）、`摘要`（`ui.ftl:503`）→ 统一为 **`动态`** 与 **`汇总`**。
- **中文关注档位打架**：`ui.ftl:114` 为 **`关注`**，`settings.ftl:139` 为 **`专注`**。
- **日文关注档位打架**：`ja/ui.ftl:114-115` 为 **`注目` / `厳戒`**，`ja/settings.ftl:139-140` 为 **`集中` / `警戒`**。
- **日文 cron 混用**：`ja/ui.ftl:200` 裸露 `cron パターン`，而中文已写为 `按重复规则`。
- **默认地址误导**：`Setup.svelte:22` 选择“自定义服务”时预填 `http://127.0.0.1:11434/v1`（仅适合 Ollama），但说明同时涵盖 Kimi / 通义 / Mistral，云端用户需手动清空；改为 `placeholder` 更合理。

---

## 六、根治方案与优先级建议

### P0（立刻止血：消除硬伤、核弹级重启与严重泄露）
1. **将 `kernel.restart()` 改为增量热更新 / 按需重启（解决 C7）**：
   - 修改 `locale`、`wake.rules.blocked`、`context.instructions`、`wake.focus` 等纯配置/状态项时，仅热重载对应插件或通知内存配置更新，**严禁全量 stop/start 整个内核**。
2. **阻断 Rust `///` 注释直通 UI（解决语境泄露链路 1）**：
   - 修改 `SchemaForm.svelte:57-60`，**彻底移除 `s.description` 读取逻辑**，所有面向用户的字段说明必须来自 `settings.ftl`；为开发者调试字段（`call-pipecat.start/uv/command/token/port`、`context.sections`、`agent.only`、`wake.sources`）标注 `x-level = "internal"` 并默认隐藏。
   - 在 `tools/check-locales.mjs` 增加 CI 门禁：拦截开发调试词（`开发时`、`in development`、`models →`、`P(now)`、`句柄`、`插件`）以及违规人称词的增量引入。
3. **修复首屏向导“本机模型”死胡同（解决 C2）**：
   - `Setup.svelte:64` 在 `provider === "device"` 且模型未 `ready` 时跳过 `check()`，直接进入主界面或引导下载进度。
4. **为 `Chat.svelte` 与 `Briefs.svelte` 增加 Markdown 渲染（解决 C1 / C8）**：
   - 统一渲染加粗、标题、列表、表格、代码块，并为聊天回复增加单条复制按钮。
5. **修复低垂硬伤（C8 / C9 / 链路 2）**：
   - `app.css:92` 补上 `input[type="url"]`。
   - 为 `provider` 建立显示名映射，消灭界面上裸露的 `own` / `device` / `draft.account` ID。
   - `Sync.svelte:114` 恢复码增加“复制”按钮；`Phone` / `McpServers` / `Scripts` / `Externals` 删除补齐 `Confirm` 二次确认。

### P1（结构治理：去人称化清洗 + 语境隔离）
1. **物理拆分 Model-Facing 与 User-Facing 文案**：
   - `locales/<lang>/` 拆分为仅供 LLM 使用的 `prompts/`（允许第一/二/三人称和工具名）与仅供界面展示的 `ui/`，前端严禁加载 `prompts/`。
2. **三语文案全面“去人称化 / 无主语化”重写**：
   - 按第四、五节规范清洗 `zh-CN`、`en`、`ja`，同步修正 `voice-no-keys` 导航路径错误、`spend-no-price` 内部路径泄露、中/日档位术语打架。
3. **收敛错误展示与避免吞错**：
   - 11 处裸吐 `error` 全部收口到 `ProblemNote`；`app.svelte.ts` 避免后台刷新/切页清空上一条未读报错；`Briefs.svelte` 的 `acted` 状态由真实草稿/通话列表状态派生而非组件临时内存。

### P2（体验闭环）
1. `Settings.svelte` 拆分为分组导航或二级页，并为所有“去设置 / 查看用量 / 电话设置”跳转按钮补齐目标区块定位（`settingsSection`）。
2. `Tasks.svelte` 增加任务编辑能力。
3. 解决 Outlook OAuth 内置 Client ID 或在邮箱页前置说明限制。
