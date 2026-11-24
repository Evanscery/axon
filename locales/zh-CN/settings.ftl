# 高级设置表单的字段：cfg-<插件>-<路径> 是名称，cfg-<插件>-<路径>-note 是说明。

## models
cfg-models-models = 各角色用的模型
cfg-models-models-note = 角色：`chat`、`wake`、`reflect`、`compact`、`judge`、`call`。未列出的角色由 `chat` 承担。
cfg-models-prices = 价格
cfg-models-prices-note = 每百万 token 的美元价格，按 `<provider>/<model>`，用于费用记录。
cfg-models-providers = 模型服务
cfg-models-providers-note = 每个服务的协议、地址和位置。
cfg-models-retries = 重试次数
cfg-models-retries-note = 遇到可能过去的失败（限流、超时）时再试的次数。
cfg-models-timeout_seconds = 超时（秒）
cfg-models-timeout_seconds-note = 一次调用最多等待的秒数。

## models-local
cfg-models-local-catalog = 模型目录
cfg-models-local-catalog-note = 可供选择的模型。每个是一个地址上的 GGUF 文件及其校验和。
cfg-models-local-dir = 文件夹
cfg-models-local-dir-note = 存放模型文件的文件夹，由应用设定；放进去的其他 `.gguf` 文件也会列出。
cfg-models-local-keep_minutes = 保持加载（分钟）
cfg-models-local-keep_minutes-note = 模型最后一次使用后在内存中保留的分钟数。
cfg-models-local-max_tokens = 最长回答
cfg-models-local-max_tokens-note = 调用方未设上限时，回答最多的 token 数。
cfg-models-local-threads = 线程数
cfg-models-local-threads-note = 回答时使用的线程数。0：设备核心数的一半。
cfg-models-local-window = 上下文窗口
cfg-models-local-window-note = 运行模型时的上下文长度（token）。越大记得越多，也越占内存。

## judge
cfg-judge-api_key = 密钥
cfg-judge-api_key-note = 判定服务的访问密钥。
cfg-judge-backend = 判定方式
cfg-judge-backend-note = 谁来回答“现在是否需要你”：`jev`、`model`（模型网关里的一个角色）或 `local`（应用内模型）。
cfg-judge-base_url = 地址
cfg-judge-base_url-note = `jev`：System One API 的地址，不含 `/v1/systemone`。
cfg-judge-location = 位置
cfg-judge-mine = 这是我自己的服务器
cfg-judge-mine-note = `jev`：服务器地址在互联网上、但确实由你自己运行时勾选；否则只有本机或局域网地址才算自托管。
cfg-judge-location-note = `jev`：服务器所在位置。决定在自托管和仅本机隐私模式下能否使用。
cfg-judge-model = 模型
cfg-judge-model-note = `jev`：模型名。`local`：应用内模型的名称。
cfg-judge-questions_per_request = 每次请求的问题数
cfg-judge-questions_per_request-note = 一次请求发送的问题数，多出的分多次发送。
cfg-judge-retries = 重试次数
cfg-judge-retries-note = 服务器繁忙时再试的次数。
cfg-judge-role = 角色
cfg-judge-role-note = `model`：回答的网关角色。
cfg-judge-timeout_ms = 超时（毫秒）
cfg-judge-timeout_ms-note = 一次请求最多等待的毫秒数。

## context
cfg-context-batch_item_chars = 批处理中每项的长度
cfg-context-batch_item_chars-note = 批处理运行中每一项显示的字符数。
cfg-context-compact_at = 开始压缩的占比
cfg-context-compact_at-note = 对话占到可用空间的这个比例时，把旧的轮次折叠成摘要……
cfg-context-compact_to = 压缩到的占比
cfg-context-compact_to-note = ……压缩到这个比例。
cfg-context-default_window = 默认窗口
cfg-context-default_window-note = 模型网关没有说明的角色所假定的上下文窗口。
cfg-context-instructions = 你的长期指示
cfg-context-instructions-note = 你用自己的话写给助手的长期指示。
cfg-context-item_chars = 查看新消息时每项的长度
cfg-context-item_chars-note = 查看新消息时每一项显示的字符数。
cfg-context-name = 助手的名字
cfg-context-name-note = 助手对自己的称呼。
cfg-context-sections = 提示词分段
cfg-context-sections-note = 为提示词添加一段内容的能力。`stable` 段很少变化，放在缓存部分；其他段每轮附上。
cfg-context-spill_days = 保留移出的文本（天）
cfg-context-spill_days-note = 移出上下文的文本在多少天内仍可读取。
cfg-context-unsure_below = 低于此值视为不确定
cfg-context-unsure_below-note = 置信度低于此值时，告诉模型判定不确定。

## memory
cfg-memory-entry_chars = 单条最长
cfg-memory-entry_chars-note = 单条记忆最多的字符数。
cfg-memory-notes_chars = 笔记容量
cfg-memory-notes_chars-note = 笔记最多容纳的字符数。
cfg-memory-profile_chars = 个人资料容量
cfg-memory-profile_chars-note = 个人资料最多容纳的字符数。

## skills
cfg-skills-body_chars = 技能正文最长
cfg-skills-body_chars-note = 技能正文最多的字符数。
cfg-skills-description_chars = 说明长度
cfg-skills-description_chars-note = 提示词中显示的说明字符数，更长的在此截断。
cfg-skills-index_chars = 技能列表容量
cfg-skills-index_chars-note = 提示词中技能列表的字符上限：已启用技能的名称和说明。
cfg-skills-versions = 保留的版本
cfg-skills-versions-note = 每个技能保留的旧版本数，用于撤销修改。

## notify
cfg-notify-body_chars = 正文最长
cfg-notify-body_chars-note = 正文最多的字符数。更长的会被拒绝，让模型缩短。
cfg-notify-keep = 历史条数
cfg-notify-keep-note = 历史中保留的通知数。

## agent
cfg-agent-budgets = token 预算
cfg-agent-budgets-note = 调用方未设定时，每种运行的 token 预算。
cfg-agent-deny = 禁用的能力
cfg-agent-deny-note = 按运行类型对模型隐藏的能力（`all` 表示全部类型）。发送邮件默认隐藏：由你确认草稿。
cfg-agent-digest_lines = 后台记录行数
cfg-agent-digest_lines-note = 保留给聊天查看的后台活动行数。
cfg-agent-max_steps = 最多工具轮数
cfg-agent-max_steps-note = 一次运行中工具调用的最多轮数。
cfg-agent-only = 专用工具列表
cfg-agent-only-note = 使用自己工具列表（而不是 `tools`）的运行类型。反思只提出修改并查询资料。
cfg-agent-reply_tokens = 最长回复
cfg-agent-reply_tokens-note = 回复最多的 token 数。
cfg-agent-roles = 各运行用的模型
cfg-agent-roles-note = 每种运行类型使用的模型角色。
cfg-agent-tool_result_chars = 工具结果显示长度
cfg-agent-tool_result_chars-note = 模型一次看到的工具结果字符数，其余可通过句柄读取。
cfg-agent-tools = 可用能力
cfg-agent-tools-note = 模型可以调用的能力。`mail.*` 匹配 `mail.` 下的所有能力。

## scheduler
cfg-scheduler-late_after_minutes = 迟到判定（分钟）
cfg-scheduler-late_after_minutes-note = 任务比预定晚这么多分钟触发即视为迟到。
cfg-scheduler-max_tasks = 最多任务数
cfg-scheduler-max_tasks-note = 同时保留的任务数上限。
cfg-scheduler-min_interval_minutes = 最短重复间隔（分钟）
cfg-scheduler-min_interval_minutes-note = 重复任务的最短间隔。每次触发都是一次模型运行。
cfg-scheduler-poll_seconds = 检查时钟间隔（秒）
cfg-scheduler-poll_seconds-note = 调度器两次查看时钟之间最长休眠的秒数，可应对设备休眠和改时间。
cfg-scheduler-timezone = 时区
cfg-scheduler-timezone-note = 任务时间所用的时区，IANA 名称，如 `Asia/Tokyo`。留空：设备的时区。

## wake
cfg-wake-batch_items = 每批项目数
cfg-wake-batch_items-note = 一次批处理最多的项目数，其余等下一批。
cfg-wake-focus = 当前关注
cfg-wake-focus-note = 用一句话说明你现在关心什么，判定会读到它。
cfg-wake-level = 提醒级别
cfg-wake-level-note = 没有其他设定时的提醒级别。
cfg-wake-levels = 各级别的阈值
choice-quiet = 安静
choice-standard = 标准
choice-focused = 专注
choice-heightened = 高度关注
choice-tls = TLS 加密
choice-starttls = STARTTLS 加密
choice-none = 无
choice-password = 密码
choice-microsoft = 微软账号登录
choice-google = Google 账号登录
choice-other = 其他
choice-third-party = 别人的云端服务
choice-self-hosted = 自己的服务器
choice-device = 这台设备上
choice-read = 只能读
choice-edit = 可以修改文件
choice-all = 全部允许
choice-jev = Jev 判定模型
choice-model = 通用模型
choice-local = 本机模型
choice-folder = 文件夹
choice-webdav = WebDAV 服务器
choice-openai = OpenAI 兼容接口
choice-anthropic = Anthropic（Claude）
choice-gemini = Google Gemini
cfg-wake-levels-item-immediate = 马上告诉你的门槛
cfg-wake-levels-item-immediate-note = 判定“需要马上看”的可能性达到这个值（0–1）就马上处理。
cfg-wake-levels-item-batch = 放进汇总的门槛
cfg-wake-levels-item-batch-note = 达到这个值（0–1）但不到上一项的，放进汇总；更低的只存下。
cfg-wake-levels-item-watch = 关注事项的门槛
cfg-wake-levels-item-watch-note = 符合正在关注的事的可能性达到这个值（0–1）就马上处理。
cfg-wake-levels-item-batch_minutes = 汇总间隔（分钟）
cfg-wake-levels-item-daily_tokens = 每日额度（token）
cfg-wake-levels-item-daily_tokens-note = 所有模型调用在 24 小时内的总量。用完后新的事只放进汇总。
settings-one-per-line = 每行一项。
cfg-wake-levels-note = 每个级别的阈值。可以只写要改的字段，其余沿用默认。助手可根据你的反馈调整阈值，但从不改每日预算。
cfg-wake-max_attempts = 最多尝试次数
cfg-wake-max_attempts-note = 一个项目失败多少次运行后就留在存储中不再处理。
cfg-wake-max_watches = 最多关注数
cfg-wake-max_watches-note = 同时生效的关注上限。
cfg-wake-priors = 发件人修正
cfg-wake-priors-note = 对包含该关键字的发件人加到 P(现在) 上的值。从反馈中学到，保持很小。
cfg-wake-question = 常设问题
cfg-wake-question-note = 判定对每个项目回答的固定问题。
cfg-wake-rules = 规则
cfg-wake-rules-note = 按发件人决定怎样处理。
cfg-wake-rules-blocked = 屏蔽的发件人
cfg-wake-rules-blocked-note = 直接存档、不询问任何人的发件人。
cfg-wake-rules-judge_bulk = 判定邮件列表
cfg-wake-rules-judge_bulk-note = 对邮件列表的邮件也询问判定。关闭：除非有关注生效，否则存为未读。
cfg-wake-rules-vip = 重要发件人
cfg-wake-rules-vip-note = 主模型总是立即阅读的发件人。
cfg-wake-run_tokens = 每次运行的 token 预算
cfg-wake-run_tokens-note = 一次查看新消息或汇总的 token 预算。
cfg-wake-sources = 来源
cfg-wake-sources-note = 其内容会作为待考虑项目的事件主题。
cfg-wake-state_chars = 判定读取的长度
cfg-wake-state_chars-note = 判定读取的项目文本字符数。
cfg-wake-watch_days = 关注时长（天）
cfg-wake-watch_days-note = 未指定结束时，一个关注持续的天数。

## mail-imap
cfg-mail-imap-accounts = 账户
cfg-mail-imap-accounts-note = 要监视和用来发信的邮件账户。
cfg-mail-imap-backfill = 首次读取的旧邮件
cfg-mail-imap-backfill-note = 账户首次连接时交出最新的这么多封已有邮件。0：只处理之后收到的。
cfg-mail-imap-body_chars = 交出的正文长度
cfg-mail-imap-body_chars-note = 每封新邮件随附的正文字符数。
cfg-mail-imap-default_account = 默认账户
cfg-mail-imap-default_account-note = 未指定账户时用来发新邮件的账户。留空：第一个账户。
cfg-mail-imap-idle_minutes = 续订 IDLE（分钟）
cfg-mail-imap-idle_minutes-note = 每隔多少分钟续订 IDLE。服务器会在 30 分钟后断开 IDLE。
cfg-mail-imap-learn_sent = 从已发邮件学习
cfg-mail-imap-learn_sent-note = 读取一次最新的这么多封已发邮件，了解你常写信给谁。0：关闭。
cfg-mail-imap-model_may_send = 无需确认即可发送
cfg-mail-imap-model_may_send-note = 让助手不经你逐封确认草稿就发送邮件。
cfg-mail-imap-save_sent = 保存已发副本
cfg-mail-imap-save_sent-note = 在服务器标记的“已发送”文件夹中保存副本。

## reflect
cfg-reflect-every_hours = 间隔（小时）
cfg-reflect-every_hours-note = 两次反思之间的小时数。0：只在被要求时。
cfg-reflect-material_chars = 材料长度
cfg-reflect-material_chars-note = 交给反思运行的材料字符数。
cfg-reflect-max_proposals = 最多修改数
cfg-reflect-max_proposals-note = 一次反思最多做出的修改数。
cfg-reflect-max_shift = 最大偏移
cfg-reflect-max_shift-note = 提醒门槛离开开始调整时位置的最大距离。
cfg-reflect-min_samples = 所需样本
cfg-reflect-min_samples-note = 调整提醒门槛前需要的已判定次数。
cfg-reflect-min_signals = 所需信号
cfg-reflect-min_signals-note = 询问模型前需要的异议和多步工作的数量。
cfg-reflect-review = 先询问
cfg-reflect-review-note = 先问你：提议等你同意后才生效。
cfg-reflect-run_tokens = token 预算
cfg-reflect-run_tokens-note = 一次反思运行的 token 预算。0：从不询问模型。
cfg-reflect-task_steps = 值得学习的步数
cfg-reflect-task_steps-note = 一次运行要有多少次工具调用，才算值得从中学习做法的工作。
cfg-reflect-tune = 调整提醒门槛
cfg-reflect-tune-note = 根据以往提醒的结果调整什么时候提醒你。
cfg-reflect-window_days = 回看天数
cfg-reflect-window_days-note = 计算时回看的天数。

## sip
cfg-sip-answer = 接听来电
cfg-sip-answer-note = 让助手接听打到这个号码的电话：说明自己是你的助手并记下留言。关闭：来电响到结束并记为未接。
cfg-sip-answer_after_seconds = 接听前等待（秒）
cfg-sip-answer_after_seconds-note = 来电响多少秒后助手接听。
cfg-sip-audio_port_first = 音频端口起始
cfg-sip-audio_port_first-note = 音频用的本地端口范围起点。0：任意空闲端口。
cfg-sip-audio_port_last = 音频端口结束
cfg-sip-audio_port_last-note = 音频用的本地端口范围终点。
cfg-sip-auth_user = 登录名
cfg-sip-auth_user-note = 服务给出的登录名与用户名不同时填写。
cfg-sip-blocked = 禁止拨打
cfg-sip-blocked-note = 永不拨打的号码，按拨号方式书写。默认包含紧急号码：不应由助手与他们通话。
cfg-sip-confirm = 拨打前询问
cfg-sip-confirm-note = 助手每次想打电话前先问你。关闭：立即拨打。
cfg-sip-language = 语言
cfg-sip-language-note = 通话未指定时这条线路上说的语言（`ja`、`zh-CN`、`en`…）。留空：应用的语言。
cfg-sip-max_minutes = 最长通话（分钟）
cfg-sip-max_minutes-note = 无论在说什么，通话这么多分钟后挂断。
cfg-sip-name = 显示名称
cfg-sip-name-note = 在网络会传递时，对方看到的你的名字。
cfg-sip-password = 密码
cfg-sip-password-note = 账户密码。保存在密钥库中，从不写入配置。
cfg-sip-port = 信令端口
cfg-sip-port-note = 信令用的本地端口。0：任意空闲端口。
cfg-sip-proxy = 代理
cfg-sip-proxy-note = 所有内容都经由这个地址（`host:port`）发送，而不是服务器自己的地址。
cfg-sip-register_seconds = 续订注册（秒）
cfg-sip-register_seconds-note = 每隔多少秒续订一次注册。
cfg-sip-ring_seconds = 无人接听放弃（秒）
cfg-sip-ring_seconds-note = 拨出的电话无人接听这么多秒后放弃。
cfg-sip-server = 服务器
cfg-sip-server-note = 你的电话服务的服务器，例如 `sip.example.net` 或 `sip.example.net:5060`。留空：没有电话线路。
cfg-sip-settle_ms = 等待最后的话（毫秒）
cfg-sip-settle_ms-note = 通话结束后，等这么多毫秒以接收转写的最后几句话再交出。
cfg-sip-user = 用户名
cfg-sip-user-note = 该服务的账户用户名或号码。

## call-pipecat
cfg-call-pipecat-announce = 声明是 AI
cfg-call-pipecat-announce-note = 每次通话开头说明是 AI 助手在说话。
cfg-call-pipecat-command = 启动命令
cfg-call-pipecat-command-note = 启动语音程序的另一条命令，在 `dir` 中运行；`{"{"}port{"}"}` 会被替换。
cfg-call-pipecat-dir = 文件夹
cfg-call-pipecat-dir-note = 语音程序解压并保存其环境的文件夹，由应用设定。
cfg-call-pipecat-engine = 引擎
cfg-call-pipecat-engine-note = 由谁来说话：`program`，应用旁的语音程序（Pipecat，桌面）；或 `native`，应用内置的引擎（手机上唯一的选择）。
cfg-call-pipecat-first_wait_seconds = 先等对方开口（秒）
cfg-call-pipecat-first_wait_seconds-note = 拨出的电话接通后，助手等对方先说话的秒数。
cfg-call-pipecat-instructions = 电话中的指示
cfg-call-pipecat-instructions-note = 助手在电话中还需遵守的其他事项。
cfg-call-pipecat-latency = 延迟模式
cfg-call-pipecat-latency-note = Fish Audio 的延迟模式：`balanced` 比 `normal` 更早开口。
cfg-call-pipecat-listen_key = Soniox 密钥
cfg-call-pipecat-listen_key-note = Soniox 密钥：把对方说的话转成文字。
cfg-call-pipecat-listen_url = Soniox 地址
cfg-call-pipecat-listen_url-note = Soniox 实时服务的另一个地址（你自己的中继）。
cfg-call-pipecat-on_behalf_of = 代表谁
cfg-call-pipecat-on_behalf_of-note = 这是谁的助手，按电话里的说法（“田中美绪”）。
cfg-call-pipecat-port = 端口
cfg-call-pipecat-port-note = 语音程序连接的本机回环端口。0：任意空闲端口。
cfg-call-pipecat-quiet_seconds = 沉默（秒）
cfg-call-pipecat-quiet_seconds-note = 没人说话多少秒后助手开口打破沉默。
cfg-call-pipecat-quiet_times = 挂断前的沉默次数
cfg-call-pipecat-quiet_times-note = 连续这样几次后结束通话。
cfg-call-pipecat-reply_tokens = 单轮最长
cfg-call-pipecat-reply_tokens-note = 一轮回答最多的 token 数。
cfg-call-pipecat-share_profile = 使用对你的了解
cfg-call-pipecat-share_profile-note = 让助手在通话中使用它记得的关于你的信息。
cfg-call-pipecat-speak_key = Fish Audio 密钥
cfg-call-pipecat-speak_key-note = Fish Audio 密钥：把助手的话说出来。
cfg-call-pipecat-speak_url = Fish Audio 地址
cfg-call-pipecat-speak_url-note = Fish Audio 实时语音服务的另一个地址。
cfg-call-pipecat-start = 启动程序
cfg-call-pipecat-start-note = 启动语音程序。开发时手动启动则关闭。
cfg-call-pipecat-token = 程序口令
cfg-call-pipecat-token-note = 语音程序连接时要出示的口令。留空：每次启动新生成。
cfg-call-pipecat-uv = uv 程序
cfg-call-pipecat-uv-note = 运行它的 `uv` 程序。留空：使用 PATH 中的。
cfg-call-pipecat-voice = 声音
cfg-call-pipecat-voice-note = 说话用的声音：Fish Audio 的声音 id。留空：Fish Audio 的默认声音。
cfg-call-pipecat-voice_model = 语音模型
cfg-call-pipecat-voice_model-note = Fish Audio 的模型。

## notify-ntfy
cfg-notify-ntfy-topic = 主题
cfg-notify-ntfy-topic-note = 手机上的 ntfy 应用订阅的主题。留空：关闭。ntfy.sh 上任何知道主题的人都能读到，所以要用足够长的随机名称。
cfg-notify-ntfy-server = 服务器
cfg-notify-ntfy-server-note = ntfy 服务器。
cfg-notify-ntfy-token = 访问令牌
cfg-notify-ntfy-token-note = 服务器要求时填写。保存在密钥库。
cfg-notify-ntfy-least = 最低紧急程度
cfg-notify-ntfy-least-note = 只推送至少这么紧急的通知。

## notify-telegram
cfg-notify-telegram-token = 机器人令牌
cfg-notify-telegram-token-note = 从 @BotFather 得到的机器人令牌。保存在密钥库。
cfg-notify-telegram-chat = 会话
cfg-notify-telegram-chat-note = 机器人发消息的会话：你和机器人的私聊。留空：关闭。
cfg-notify-telegram-least = 最低紧急程度
cfg-notify-telegram-least-note = 只推送至少这么紧急的通知。
cfg-notify-telegram-api = Bot API 地址
cfg-notify-telegram-api-note = Telegram Bot API 的地址。

## script-host
cfg-script-host-scripts = 脚本
cfg-script-host-memory_mb = 每个脚本的内存（MB）
cfg-script-host-seconds = 时间上限（秒）
cfg-script-host-scripts-note = 脚本，按名称（字母、数字、_ 和 -）。在“脚本”一栏编辑更方便。
cfg-script-host-memory_mb-note = 一个脚本最多能用的内存（MB）。
cfg-script-host-seconds-note = 一次工具调用或一个事件最长能用的时间（秒）。

## external-agent
cfg-external-agent-agents = Agent
cfg-external-agent-agents-note = 按名称列出的外部 agent：程序、参数、文件夹、权限。
cfg-external-agent-minutes = 单个任务的时限（分钟）
cfg-external-agent-minutes-note = 超过后任务会被取消。
cfg-external-agent-idle_minutes = 闲置关闭（分钟）
cfg-external-agent-idle_minutes-note = 这么久没有任务时关闭程序，它的会话随之结束。

## sync
cfg-sync-storage = 存储
cfg-sync-storage-note = 保险库所在的位置。
cfg-sync-folder = 文件夹
cfg-sync-folder-note = 用文件夹存储时的文件夹。
cfg-sync-webdav_url = WebDAV 地址
cfg-sync-webdav_url-note = 用 WebDAV 存储时，那个文件夹的地址。
cfg-sync-webdav_user = WebDAV 用户名
cfg-sync-webdav_user-note = WebDAV 服务器的用户名。
cfg-sync-webdav_password = WebDAV 密码
cfg-sync-webdav_password-note = 保存在密钥库。
cfg-sync-device_name = 这台设备的名称
cfg-sync-device_name-note = 在其他设备上显示的名称。
cfg-sync-minutes = 同步间隔（分钟）
cfg-sync-minutes-note = 两次同步之间的分钟数；有变化时会提前同步。0：只在手动要求时同步。
cfg-sync-skip = 不同步
cfg-sync-skip-note = 不带到其他设备的内容：memory、skills。

## audio-device
cfg-audio-device-input = 麦克风
cfg-audio-device-output = 扬声器

## mcp-client
cfg-mcp-client-call_seconds = 工具超时（秒）
cfg-mcp-client-call_seconds-note = 工具调用超过这么多秒就放弃。
cfg-mcp-client-check_seconds = 检查间隔（秒）
cfg-mcp-client-check_seconds-note = 每隔多少秒询问已连接的服务是否还在。
cfg-mcp-client-result_chars = 回答长度
cfg-mcp-client-result_chars-note = 交给助手的工具回答字符数，其余截断。
cfg-mcp-client-retry_seconds = 最长重连间隔（秒）
cfg-mcp-client-retry_seconds-note = 连不上的服务两次尝试之间最长等待的秒数。
cfg-mcp-client-servers = 服务
cfg-mcp-client-servers-note = 助手可以使用其工具的 MCP 服务。

## 各部件
part-models = 模型网关
part-models-local = 本机模型
part-config = 设置
part-judge = 判定
part-context = 上下文
part-memory = 记忆
part-skills = 技能
part-notify = 通知
part-agent = 助手运行
part-scheduler = 定时任务
part-wake = 新消息提醒
part-mail-imap = 邮件
part-reflect = 反思
part-sip = 电话线路
part-call-pipecat = 通话语音
part-audio-device = 声音设备
part-sync = 其他设备
part-external-agent = 外部 agent
part-script-host = 脚本
part-notify-ntfy = 推送到手机（ntfy）
part-notify-telegram = 推送到手机（Telegram）
part-mcp-client = 连接的工具
