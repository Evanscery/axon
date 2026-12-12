# Advanced settings form: cfg-<module>-<path> is a name, -note its explanation; choice-* are options; part-* module names.

## models
cfg-models-models = Model per use
cfg-models-models-note = Model for chat, new-mail checks, auto-tuning, context compression and so on. Unset uses fall back to the chat model.
cfg-models-models-item-provider = Service
cfg-models-models-item-model = Model name
cfg-models-models-item-window = Context length (tokens)
cfg-models-models-item-window-note = 0: the service's default.
cfg-models-models-item-temperature = Randomness
cfg-models-models-item-temperature-note = 0–2; higher varies more. Empty: the service's default.
cfg-models-providers = Model services
cfg-models-providers-note = Each service's interface, address and key.
cfg-models-providers-item-protocol = Interface
cfg-models-providers-item-base_url = Address
cfg-models-providers-item-base_url-note = Empty: the service's official address.
cfg-models-providers-item-api_key = API key
cfg-models-providers-item-api_key-note = Kept encrypted on this device only.
cfg-models-providers-item-location = Where it runs
cfg-models-providers-item-location-note = Decides whether each privacy mode allows it.
cfg-models-providers-item-mine = Self-hosted server
cfg-models-providers-item-mine-note = Tick for a self-hosted server on a public address; local and LAN addresses count as self-hosted already.
cfg-models-retries = Retries
cfg-models-retries-note = Retries after a temporary error such as a rate limit or timeout.
cfg-models-timeout_seconds = Timeout (seconds)
cfg-models-timeout_seconds-note = Longest wait for one call.
cfg-models-prices = Model prices
cfg-models-prices-note = US dollars per million tokens, for the spending figures.
cfg-models-prices-item-input = Input
cfg-models-prices-item-output = Output
cfg-models-prices-item-cached = Cached input

## models-local
cfg-models-local-window = Context length (tokens)
cfg-models-local-window-note = Longer reads more and uses more memory.
cfg-models-local-threads = Threads
cfg-models-local-threads-note = 0: half the processor cores.
cfg-models-local-keep_minutes = Keep loaded (minutes)
cfg-models-local-keep_minutes-note = How long the model stays in memory after its last use.
cfg-models-local-max_tokens = Longest answer (tokens)

## judge
cfg-judge-backend = Judged by
cfg-judge-backend-note = Model that decides whether new mail is urgent.
cfg-judge-base_url = Judge service address
cfg-judge-base_url-note = For the Jev judge model only.
cfg-judge-model = Judge model name
cfg-judge-api_key = Judge service key
cfg-judge-api_key-note = Kept encrypted on this device only.
cfg-judge-location = Where it runs
cfg-judge-location-note = Decides whether each privacy mode allows it.
cfg-judge-mine = Self-hosted server
cfg-judge-mine-note = Tick for a self-hosted server on a public address; local and LAN addresses count as self-hosted already.
cfg-judge-timeout_ms = Timeout (ms)
cfg-judge-retries = Retries
cfg-judge-retries-note = Retries while the service is busy.

## context
cfg-context-name = Assistant name
cfg-context-instructions = Standing instructions
cfg-context-instructions-note = Followed in every chat and background task.
cfg-context-compact_at = Compress at
cfg-context-compact_at-note = When a conversation fills this share (0–1) of the context, earlier turns become a summary.
cfg-context-compact_to = Compress to
cfg-context-compact_to-note = Share (0–1) the conversation takes after compression.

## memory
cfg-memory-profile_chars = User profile size (characters)
cfg-memory-notes_chars = Working notes size (characters)
cfg-memory-entry_chars = Longest entry (characters)

## skills
cfg-skills-body_chars = Longest skill (characters)
cfg-skills-versions = Versions kept
cfg-skills-versions-note = Earlier versions kept per skill, for undoing a change.

## notify
cfg-notify-keep = Briefs kept

## agent
cfg-agent-budgets = Allowance per run (tokens)
cfg-agent-budgets-note = Token limit per kind of run; it stops once reached.
cfg-agent-max_steps = Most tool rounds
cfg-agent-max_steps-note = Most rounds of tool calls in one run.
cfg-agent-reply_tokens = Longest reply (tokens)

## scheduler
cfg-scheduler-timezone = Time zone
cfg-scheduler-timezone-note = Such as Europe/London. Empty: the device's.
cfg-scheduler-min_interval_minutes = Shortest repeat (minutes)
cfg-scheduler-min_interval_minutes-note = Each run calls a model.
cfg-scheduler-max_tasks = Most tasks

## wake
cfg-wake-level = Attention level
cfg-wake-focus = Current focus
cfg-wake-focus-note = One sentence on what matters now; used when judging urgency.
cfg-wake-levels = Thresholds per level
cfg-wake-levels-note = Auto-tuned from feedback; the daily allowance never is.
cfg-wake-levels-item-immediate = Push-now threshold
cfg-wake-levels-item-immediate-note = Pushed at once from this urgency (0–1).
cfg-wake-levels-item-batch = Summary threshold
cfg-wake-levels-item-batch-note = From here up to the push-now threshold goes to the summary; below is archived only.
cfg-wake-levels-item-watch = Watch-match threshold
cfg-wake-levels-item-watch-note = Pushed at once when a watch matches this well (0–1).
cfg-wake-levels-item-batch_minutes = Minutes between summaries
cfg-wake-levels-item-daily_tokens = Daily allowance (tokens)
cfg-wake-levels-item-daily_tokens-note = All model calls in 24 hours; once used up, new items go to the summary.
cfg-wake-rules = Sender rules
cfg-wake-rules-blocked = Blocked senders
cfg-wake-rules-blocked-note = New mail is archived only: not judged, not pushed.
cfg-wake-rules-vip = Important senders
cfg-wake-rules-vip-note = New mail is always read at once by the main model.
cfg-wake-rules-judge_bulk = Judge bulk mail
cfg-wake-rules-judge_bulk-note = Off: bulk and newsletter mail is archived unless a watch matches.
cfg-wake-run_tokens = Allowance per check (tokens)
cfg-wake-batch_items = Most items per summary
cfg-wake-watch_days = Default watch length (days)
cfg-wake-max_watches = Most watches

## mail-imap
cfg-mail-imap-default_account = Default sending account
cfg-mail-imap-default_account-note = Empty: the first account.
cfg-mail-imap-backfill = Existing mail read at first
cfg-mail-imap-backfill-note = 0: only mail that arrives afterwards.
cfg-mail-imap-learn_sent = Sent mail to learn from
cfg-mail-imap-learn_sent-note = Read once to learn frequent contacts. 0: off.
cfg-mail-imap-save_sent = Keep sent copies
cfg-mail-imap-save_sent-note = Saves a copy in the server's Sent folder.
cfg-mail-imap-model_may_send = Send without review
cfg-mail-imap-model_may_send-note = On: mail can go out without a draft being reviewed.

## reflect
cfg-reflect-review = Confirm changes first
cfg-reflect-review-note = Auto-tuning proposals apply only once approved.
cfg-reflect-tune = Tune alert thresholds
cfg-reflect-tune-note = Based on feedback to past alerts.
cfg-reflect-every_hours = Hours between reviews
cfg-reflect-every_hours-note = 0: only when started by hand.
cfg-reflect-window_days = Days looked back
cfg-reflect-run_tokens = Allowance per review (tokens)
cfg-reflect-run_tokens-note = 0: no model call; thresholds only.
cfg-reflect-max_proposals = Most proposals per review
cfg-reflect-min_samples = Samples needed to tune
cfg-reflect-max_shift = Largest threshold shift
cfg-reflect-max_shift-note = Most a threshold may move from where tuning began.

## sip
cfg-sip-server = SIP server
cfg-sip-server-note = Such as sip.example.net. Empty: no phone line.
cfg-sip-user = User name or number
cfg-sip-password = Password
cfg-sip-password-note = Kept encrypted on this device only.
cfg-sip-auth_user = Authentication name
cfg-sip-auth_user-note = Only when it differs from the user name.
cfg-sip-name = Display name
cfg-sip-proxy = Proxy
cfg-sip-proxy-note = host:port. Empty: straight to the server.
cfg-sip-language = Call language
cfg-sip-language-note = Empty: the app's language.
cfg-sip-answer = AI answers calls
cfg-sip-answer-note = Says it is an AI and takes a message. Off: calls are logged as missed.
cfg-sip-answer_after_seconds = Rings before answering (seconds)
cfg-sip-confirm = Confirm before calling
cfg-sip-confirm-note = Off: calls are placed straight away.
cfg-sip-blocked = Numbers never called
cfg-sip-blocked-note = Emergency numbers are included by default.
cfg-sip-max_minutes = Longest call (minutes)
cfg-sip-ring_seconds = Ring before giving up (seconds)

## call-pipecat
cfg-call-pipecat-listen_key = Soniox key
cfg-call-pipecat-listen_key-note = For speech to text. Kept encrypted on this device only.
cfg-call-pipecat-speak_key = Fish Audio key
cfg-call-pipecat-speak_key-note = For speech. Kept encrypted on this device only.
cfg-call-pipecat-voice = Voice
cfg-call-pipecat-voice-note = A Fish Audio voice ID. Empty: the default voice.
cfg-call-pipecat-voice_model = Speech model
cfg-call-pipecat-on_behalf_of = On behalf of
cfg-call-pipecat-on_behalf_of-note = Name used on the call, such as “Mio Tanaka”.
cfg-call-pipecat-announce = Say it is an AI
cfg-call-pipecat-announce-note = At the start of every call.
cfg-call-pipecat-instructions = Call instructions
cfg-call-pipecat-share_profile = Use the user profile on calls
cfg-call-pipecat-reply_tokens = Longest turn (tokens)
cfg-call-pipecat-first_wait_seconds = Wait for the other side to speak (seconds)
cfg-call-pipecat-quiet_seconds = Silence before speaking (seconds)
cfg-call-pipecat-quiet_times = Silences before hanging up

## notify-ntfy
cfg-notify-ntfy-topic = Topic
cfg-notify-ntfy-topic-note = The topic the ntfy app subscribes to. Anyone who knows it can read it: use a long random name. Empty: off.
cfg-notify-ntfy-server = Server
cfg-notify-ntfy-token = Access token
cfg-notify-ntfy-token-note = When the server asks for one. Kept encrypted on this device only.
cfg-notify-ntfy-least = What is pushed

## notify-telegram
cfg-notify-telegram-token = Bot token
cfg-notify-telegram-token-note = From @BotFather. Kept encrypted on this device only.
cfg-notify-telegram-chat = Chat ID
cfg-notify-telegram-chat-note = Empty: off.
cfg-notify-telegram-least = What is pushed

## script-host
cfg-script-host-memory_mb = Memory per script (MB)
cfg-script-host-seconds = Time limit per run (seconds)

## external-agent
cfg-external-agent-minutes = Time limit per task (minutes)
cfg-external-agent-idle_minutes = Close when idle (minutes)
cfg-external-agent-idle_minutes-note = The program closes after this long without a task.

## sync
cfg-sync-device_name = Device name
cfg-sync-device_name-note = Shown on other devices.
cfg-sync-minutes = Minutes between syncs
cfg-sync-minutes-note = Sooner when something changes. 0: by hand only.
cfg-sync-skip = Not synced
cfg-sync-skip-note = One per line: memory, skills.

## audio-device
cfg-audio-device-input = Microphone
cfg-audio-device-input-note = Empty: the system default.
cfg-audio-device-output = Speaker
cfg-audio-device-output-note = Empty: the system default.

## mcp-client
cfg-mcp-client-call_seconds = Tool time limit (seconds)
cfg-mcp-client-call_seconds-note = Longest wait for one tool call.

## 选项 / choices
choice-quiet = Quiet
choice-standard = Standard
choice-focused = Focused
choice-heightened = Heightened
choice-tls = TLS
choice-starttls = STARTTLS
choice-none = None
choice-password = Password
choice-microsoft = Microsoft account
choice-google = Google account
choice-other = Other
choice-third-party = Third-party cloud
choice-self-hosted = Self-hosted
choice-device = This device
choice-read = Read only
choice-edit = May edit files
choice-all = Everything
choice-jev = Jev judge model
choice-model = A general model
choice-local = On-device model
choice-folder = Folder
choice-webdav = WebDAV
choice-openai = OpenAI-compatible
choice-anthropic = Anthropic
choice-gemini = Gemini
choice-urgent = Urgent only
choice-normal = Urgent and normal
choice-digest = Everything, summaries too
choice-chat = Chat
choice-wake = New mail
choice-batch = Summary
choice-schedule = Scheduled tasks
choice-reflect = Auto-tuning
choice-compact = Context compression
choice-judge = Urgency check
choice-call = Calls
settings-one-per-line = One per line.

## 模块 / modules
part-models = Model services
part-models-local = On-device model
part-config = Settings
part-judge = Urgency check
part-context = Context
part-memory = Memory
part-skills = Skills
part-notify = Briefs
part-agent = Chat and task runs
part-scheduler = Scheduled tasks
part-wake = New mail handling
part-mail-imap = Mail
part-reflect = Auto-tuning
part-sip = Phone line
part-call-pipecat = Call voice
part-audio-device = Audio devices
part-sync = Sync
part-external-agent = Coding agents
part-script-host = Scripts
part-notify-ntfy = Phone push (ntfy)
part-notify-telegram = Phone push (Telegram)
part-mcp-client = Tool services
