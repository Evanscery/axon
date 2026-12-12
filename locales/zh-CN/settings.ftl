# 高级设置表单：cfg-<模块>-<路径> 为名称，-note 为说明；choice-* 为选项；part-* 为模块名。

## models
cfg-models-models = 各用途的模型
cfg-models-models-note = 对话、新消息判断、自动调整、上下文压缩等各自使用的模型。未设置的用途沿用对话模型。
cfg-models-models-item-provider = 服务
cfg-models-models-item-model = 模型名
cfg-models-models-item-window = 上下文长度（token）
cfg-models-models-item-window-note = 0：按服务的默认值。
cfg-models-models-item-temperature = 随机性
cfg-models-models-item-temperature-note = 0–2，越高越发散。留空：服务默认。
cfg-models-providers = 模型服务
cfg-models-providers-note = 各服务的接口类型、地址与密钥。
cfg-models-providers-item-protocol = 接口类型
cfg-models-providers-item-base_url = 地址
cfg-models-providers-item-base_url-note = 留空：服务的官方地址。
cfg-models-providers-item-api_key = API 密钥
cfg-models-providers-item-api_key-note = 仅加密保存在本机。
cfg-models-providers-item-location = 服务位置
cfg-models-providers-item-location-note = 决定隐私模式下能否使用。
cfg-models-providers-item-mine = 自建服务器
cfg-models-providers-item-mine-note = 公网地址上的自建服务器勾选此项；本机和局域网地址自动视为自建。
cfg-models-retries = 重试次数
cfg-models-retries-note = 限流、超时等临时错误的重试次数。
cfg-models-timeout_seconds = 超时（秒）
cfg-models-timeout_seconds-note = 单次调用的最长等待时间。
cfg-models-prices = 模型价格
cfg-models-prices-note = 每百万 token 的美元价格，用于用量统计。
cfg-models-prices-item-input = 输入
cfg-models-prices-item-output = 输出
cfg-models-prices-item-cached = 缓存命中的输入

## models-local
cfg-models-local-window = 上下文长度（token）
cfg-models-local-window-note = 越长可读的内容越多，内存占用也越高。
cfg-models-local-threads = 线程数
cfg-models-local-threads-note = 0：处理器核心数的一半。
cfg-models-local-keep_minutes = 保持加载（分钟）
cfg-models-local-keep_minutes-note = 最后一次使用后在内存中保留的时长。
cfg-models-local-max_tokens = 回答长度上限（token）

## judge
cfg-judge-backend = 判断方式
cfg-judge-backend-note = 判断新消息是否紧急所用的模型。
cfg-judge-base_url = 判断服务地址
cfg-judge-base_url-note = 仅用于 Jev 判定模型。
cfg-judge-model = 判断模型名
cfg-judge-api_key = 判断服务密钥
cfg-judge-api_key-note = 仅加密保存在本机。
cfg-judge-location = 服务位置
cfg-judge-location-note = 决定隐私模式下能否使用。
cfg-judge-mine = 自建服务器
cfg-judge-mine-note = 公网地址上的自建服务器勾选此项；本机和局域网地址自动视为自建。
cfg-judge-timeout_ms = 超时（毫秒）
cfg-judge-retries = 重试次数
cfg-judge-retries-note = 服务繁忙时的重试次数。

## context
cfg-context-name = 助手名称
cfg-context-instructions = 长期指示
cfg-context-instructions-note = 每次对话和后台任务都会遵守。
cfg-context-compact_at = 触发压缩的占比
cfg-context-compact_at-note = 对话占上下文长度达到此比例（0–1）时，较早内容将被压缩。
cfg-context-compact_to = 压缩目标占比
cfg-context-compact_to-note = 压缩后对话所占的比例（0–1）。

## memory
cfg-memory-profile_chars = 用户画像容量（字符）
cfg-memory-notes_chars = 执行经验容量（字符）
cfg-memory-entry_chars = 单条上限（字符）

## skills
cfg-skills-body_chars = 技能正文上限（字符）
cfg-skills-versions = 保留版本数
cfg-skills-versions-note = 每个技能保留的旧版本，用于撤销修改。

## notify
cfg-notify-keep = 动态保留条数

## agent
cfg-agent-budgets = 单次运行额度（token）
cfg-agent-budgets-note = 各类运行的 token 上限，超出即停止。
cfg-agent-max_steps = 工具调用轮数上限
cfg-agent-max_steps-note = 单次运行中调用工具的最多轮数。
cfg-agent-reply_tokens = 回复长度上限（token）

## scheduler
cfg-scheduler-timezone = 时区
cfg-scheduler-timezone-note = 如 Asia/Shanghai。留空：设备时区。
cfg-scheduler-min_interval_minutes = 最短重复间隔（分钟）
cfg-scheduler-min_interval_minutes-note = 每次执行都会调用模型。
cfg-scheduler-max_tasks = 任务数上限

## wake
cfg-wake-level = 提醒级别
cfg-wake-focus = 当前关注重点
cfg-wake-focus-note = 一句话描述近期关心的事，判断紧急度时参考。
cfg-wake-levels = 各级别阈值
cfg-wake-levels-note = 可随反馈自动调整；每日额度不会被自动修改。
cfg-wake-levels-item-immediate = 立即推送阈值
cfg-wake-levels-item-immediate-note = 紧急度（0–1）达到此值即推送。
cfg-wake-levels-item-batch = 汇总阈值
cfg-wake-levels-item-batch-note = 介于此值与立即推送阈值之间的进入汇总，更低的仅归档。
cfg-wake-levels-item-watch = 关注命中阈值
cfg-wake-levels-item-watch-note = 与关注事项的匹配度（0–1）达到此值即推送。
cfg-wake-levels-item-batch_minutes = 汇总间隔（分钟）
cfg-wake-levels-item-daily_tokens = 每日额度（token）
cfg-wake-levels-item-daily_tokens-note = 24 小时内所有模型调用的总量；用完后新消息转入汇总。
cfg-wake-rules = 发件人规则
cfg-wake-rules-blocked = 已屏蔽发件人
cfg-wake-rules-blocked-note = 新邮件仅归档，不判断也不推送。
cfg-wake-rules-vip = 重要发件人
cfg-wake-rules-vip-note = 新邮件始终由主模型立即阅读。
cfg-wake-rules-judge_bulk = 判断群发邮件
cfg-wake-rules-judge_bulk-note = 关闭：群发与订阅邮件在无关注命中时仅归档。
cfg-wake-run_tokens = 单次处理额度（token）
cfg-wake-batch_items = 单次汇总条数上限
cfg-wake-watch_days = 关注默认时长（天）
cfg-wake-max_watches = 关注数上限

## mail-imap
cfg-mail-imap-default_account = 默认发件邮箱
cfg-mail-imap-default_account-note = 留空：第一个邮箱。
cfg-mail-imap-backfill = 首次同步旧邮件数
cfg-mail-imap-backfill-note = 0：只处理之后收到的邮件。
cfg-mail-imap-learn_sent = 参考的已发邮件数
cfg-mail-imap-learn_sent-note = 读取一次，用于识别常用联系人。0：关闭。
cfg-mail-imap-save_sent = 保存已发副本
cfg-mail-imap-save_sent-note = 在服务器的“已发送”文件夹保存副本。
cfg-mail-imap-model_may_send = 免确认发送
cfg-mail-imap-model_may_send-note = 开启后邮件可不经草稿确认直接发出。

## reflect
cfg-reflect-review = 变更前需确认
cfg-reflect-review-note = 自动调整提案经同意后才生效。
cfg-reflect-tune = 调整提醒阈值
cfg-reflect-tune-note = 依据过往提醒的反馈调整。
cfg-reflect-every_hours = 调整间隔（小时）
cfg-reflect-every_hours-note = 0：仅手动触发。
cfg-reflect-window_days = 回看天数
cfg-reflect-run_tokens = 单次额度（token）
cfg-reflect-run_tokens-note = 0：不调用模型，仅调整阈值。
cfg-reflect-max_proposals = 单次提案上限
cfg-reflect-min_samples = 调整所需样本数
cfg-reflect-max_shift = 阈值最大偏移
cfg-reflect-max_shift-note = 相对开始调整时的最大变化量。

## sip
cfg-sip-server = SIP 服务器
cfg-sip-server-note = 如 sip.example.net。留空：无电话线路。
cfg-sip-user = 用户名或号码
cfg-sip-password = 密码
cfg-sip-password-note = 仅加密保存在本机。
cfg-sip-auth_user = 认证用户名
cfg-sip-auth_user-note = 与用户名不同时填写。
cfg-sip-name = 显示名称
cfg-sip-proxy = 代理
cfg-sip-proxy-note = host:port 格式。留空：直连服务器。
cfg-sip-language = 通话语言
cfg-sip-language-note = 留空：界面语言。
cfg-sip-answer = AI 接听来电
cfg-sip-answer-note = 接听后表明 AI 身份并记录留言。关闭：来电记为未接。
cfg-sip-answer_after_seconds = 接听前等待（秒）
cfg-sip-confirm = 去电前确认
cfg-sip-confirm-note = 关闭：直接拨出。
cfg-sip-blocked = 禁止拨打的号码
cfg-sip-blocked-note = 默认包含紧急号码。
cfg-sip-max_minutes = 通话时长上限（分钟）
cfg-sip-ring_seconds = 无人接听超时（秒）

## call-pipecat
cfg-call-pipecat-listen_key = Soniox 密钥
cfg-call-pipecat-listen_key-note = 用于语音转文字。仅加密保存在本机。
cfg-call-pipecat-speak_key = Fish Audio 密钥
cfg-call-pipecat-speak_key-note = 用于语音合成。仅加密保存在本机。
cfg-call-pipecat-voice = 声音
cfg-call-pipecat-voice-note = Fish Audio 的声音 ID。留空：默认声音。
cfg-call-pipecat-voice_model = 语音模型
cfg-call-pipecat-on_behalf_of = 代表的人
cfg-call-pipecat-on_behalf_of-note = 通话中自我介绍时使用的称呼，如“田中美绪”。
cfg-call-pipecat-announce = 声明 AI 身份
cfg-call-pipecat-announce-note = 每通电话开头声明。
cfg-call-pipecat-instructions = 通话指示
cfg-call-pipecat-share_profile = 通话中使用用户画像
cfg-call-pipecat-reply_tokens = 单轮回答上限（token）
cfg-call-pipecat-first_wait_seconds = 接通后等待对方开口（秒）
cfg-call-pipecat-quiet_seconds = 沉默多久后开口（秒）
cfg-call-pipecat-quiet_times = 挂断前的沉默次数

## notify-ntfy
cfg-notify-ntfy-topic = 主题
cfg-notify-ntfy-topic-note = 手机 ntfy 应用订阅的主题。知道主题即可读取，请用足够长的随机名称。留空：关闭。
cfg-notify-ntfy-server = 服务器
cfg-notify-ntfy-token = 访问令牌
cfg-notify-ntfy-token-note = 服务器要求时填写。仅加密保存在本机。
cfg-notify-ntfy-least = 推送范围

## notify-telegram
cfg-notify-telegram-token = 机器人令牌
cfg-notify-telegram-token-note = 来自 @BotFather。仅加密保存在本机。
cfg-notify-telegram-chat = 会话 ID
cfg-notify-telegram-chat-note = 留空：关闭。
cfg-notify-telegram-least = 推送范围

## script-host
cfg-script-host-memory_mb = 单个脚本内存上限（MB）
cfg-script-host-seconds = 单次运行时限（秒）

## external-agent
cfg-external-agent-minutes = 单个任务时限（分钟）
cfg-external-agent-idle_minutes = 闲置关闭（分钟）
cfg-external-agent-idle_minutes-note = 无任务达到此时长后关闭程序。

## sync
cfg-sync-device_name = 设备名称
cfg-sync-device_name-note = 在其他设备上显示。
cfg-sync-minutes = 同步间隔（分钟）
cfg-sync-minutes-note = 有变化时提前同步。0：仅手动。
cfg-sync-skip = 不同步的内容
cfg-sync-skip-note = 每行一项：memory（记忆）、skills（技能）。

## audio-device
cfg-audio-device-input = 麦克风
cfg-audio-device-input-note = 留空：系统默认。
cfg-audio-device-output = 扬声器
cfg-audio-device-output-note = 留空：系统默认。

## mcp-client
cfg-mcp-client-call_seconds = 工具超时（秒）
cfg-mcp-client-call_seconds-note = 单次工具调用的最长等待时间。

## 选项 / choices
choice-quiet = 安静
choice-standard = 标准
choice-focused = 关注
choice-heightened = 高度关注
choice-tls = TLS
choice-starttls = STARTTLS
choice-none = 无
choice-password = 密码
choice-microsoft = Microsoft 账号
choice-google = Google 账号
choice-other = 其他
choice-third-party = 第三方云服务
choice-self-hosted = 自建服务器
choice-device = 本机
choice-read = 只读
choice-edit = 可修改文件
choice-all = 全部允许
choice-jev = Jev 判定模型
choice-model = 通用模型
choice-local = 本机模型
choice-folder = 文件夹
choice-webdav = WebDAV
choice-openai = OpenAI 兼容
choice-anthropic = Anthropic
choice-gemini = Gemini
choice-urgent = 仅紧急
choice-normal = 紧急与普通
choice-digest = 全部（含汇总）
choice-chat = 对话
choice-wake = 新消息处理
choice-batch = 汇总
choice-schedule = 定时任务
choice-reflect = 自动调整
choice-compact = 上下文压缩
choice-judge = 紧急度判断
choice-call = 通话
settings-one-per-line = 每行一项。

## 模块 / modules
part-models = 模型服务
part-models-local = 本机模型
part-config = 设置
part-judge = 紧急度判断
part-context = 上下文
part-memory = 记忆
part-skills = 技能
part-notify = 动态
part-agent = 对话与任务执行
part-scheduler = 定时任务
part-wake = 新消息处理
part-mail-imap = 邮件
part-reflect = 自动调整
part-sip = 电话线路
part-call-pipecat = 通话语音
part-audio-device = 音频设备
part-sync = 多设备同步
part-external-agent = 编程助手
part-script-host = 脚本
part-notify-ntfy = 手机推送（ntfy）
part-notify-telegram = 手机推送（Telegram）
part-mcp-client = 工具服务
