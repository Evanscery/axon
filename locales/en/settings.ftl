# Labels of the settings in the advanced form: cfg-<plugin>-<path> is a field's name,
# cfg-<plugin>-<path>-note its explanation where the settings' own text is missing.

## models
cfg-models-models = Models per role
cfg-models-prices = Prices
cfg-models-providers = Services
cfg-models-providers-note = Protocol, address and location of each service.
cfg-models-retries = Retries
cfg-models-timeout_seconds = Time limit (seconds)
cfg-models-timeout_seconds-note = Longest wait for one call, in seconds.

## models-local
cfg-models-local-catalog = Catalog
cfg-models-local-dir = Folder
cfg-models-local-keep_minutes = Keep loaded (minutes)
cfg-models-local-max_tokens = Longest answer
cfg-models-local-threads = Threads
cfg-models-local-window = Context window

## judge
cfg-judge-api_key = Key
cfg-judge-api_key-note = Access key of the judge service.
cfg-judge-backend = Judge
cfg-judge-backend-note = What answers "does this need you now": `jev`, `model` (a role of the model gateway) or `local` (a model inside the app).
cfg-judge-base_url = Address
cfg-judge-location = Location
cfg-judge-mine = My own server
cfg-judge-model = Model
cfg-judge-questions_per_request = Questions per request
cfg-judge-retries = Retries
cfg-judge-role = Role
cfg-judge-timeout_ms = Time limit (ms)
cfg-judge-timeout_ms-note = Longest wait for one request, in milliseconds.

## context
cfg-context-batch_item_chars = Item length in a batch
cfg-context-compact_at = Summarize at
cfg-context-compact_to = Summarize down to
cfg-context-default_window = Default window
cfg-context-instructions = Your instructions
cfg-context-item_chars = Item length when woken
cfg-context-name = Assistant's name
cfg-context-sections = Prompt sections
cfg-context-spill_days = Keep set-aside text (days)
cfg-context-unsure_below = Unsure below

## memory
cfg-memory-entry_chars = Longest entry
cfg-memory-notes_chars = Notes size
cfg-memory-profile_chars = Profile size

## skills
cfg-skills-body_chars = Longest skill
cfg-skills-description_chars = Description length
cfg-skills-index_chars = Skill list size
cfg-skills-versions = Versions kept

## notify
cfg-notify-body_chars = Longest message
cfg-notify-keep = History size

## agent
cfg-agent-budgets = Token budgets
cfg-agent-deny = Withheld tools
cfg-agent-digest_lines = Background lines kept
cfg-agent-max_steps = Most tool rounds
cfg-agent-only = Own tool lists
cfg-agent-reply_tokens = Longest reply
cfg-agent-roles = Model per run
cfg-agent-tool_result_chars = Tool result shown
cfg-agent-tools = Tools

## scheduler
cfg-scheduler-late_after_minutes = Late after (minutes)
cfg-scheduler-max_tasks = Most tasks
cfg-scheduler-min_interval_minutes = Shortest repeat (minutes)
cfg-scheduler-poll_seconds = Clock check (seconds)
cfg-scheduler-timezone = Time zone

## wake
cfg-wake-batch_items = Items per batch
cfg-wake-focus = Current focus
cfg-wake-level = Attention level
cfg-wake-levels = Level thresholds
choice-quiet = Quiet
choice-standard = Standard
choice-focused = Focused
choice-heightened = Heightened
choice-tls = TLS
choice-starttls = STARTTLS
choice-none = None
choice-password = Password
choice-microsoft = Microsoft sign-in
choice-google = Google sign-in
choice-other = Other
choice-third-party = Someone else's service
choice-self-hosted = My own server
choice-device = On this device
choice-read = Read only
choice-edit = May edit files
choice-all = Everything
choice-jev = Jev judge model
choice-model = A general model
choice-local = The model on this device
choice-folder = Folder
choice-webdav = WebDAV server
choice-openai = OpenAI-compatible
choice-anthropic = Anthropic (Claude)
choice-gemini = Google Gemini
cfg-wake-levels-item-immediate = Threshold to tell at once
cfg-wake-levels-item-immediate-note = Handled at once when the chance it needs you now reaches this (0–1).
cfg-wake-levels-item-batch = Threshold for the summary
cfg-wake-levels-item-batch-note = From this (0–1) up to the one above it goes to the summary; below, it is only kept.
cfg-wake-levels-item-watch = Threshold for a watch
cfg-wake-levels-item-watch-note = Handled at once when the chance it matches a watch reaches this (0–1).
cfg-wake-levels-item-batch_minutes = Minutes between summaries
cfg-wake-levels-item-daily_tokens = Daily allowance (tokens)
cfg-wake-levels-item-daily_tokens-note = All model calls in 24 hours. Once used up, new things wait for the summary.
settings-one-per-line = One per line.
cfg-wake-max_attempts = Most attempts
cfg-wake-max_watches = Most watches
cfg-wake-max_watches-note = Watches active at once at most.
cfg-wake-priors = Sender adjustments
cfg-wake-question = Standing question
cfg-wake-rules = Rules
cfg-wake-rules-note = What to do by sender.
cfg-wake-rules-blocked = Blocked senders
cfg-wake-rules-judge_bulk = Judge mailing lists
cfg-wake-rules-vip = Important senders
cfg-wake-run_tokens = Token budget per run
cfg-wake-sources = Sources
cfg-wake-state_chars = Text the judge reads
cfg-wake-watch_days = Watch length (days)

## mail-imap
cfg-mail-imap-accounts = Accounts
cfg-mail-imap-backfill = Earlier mail at first
cfg-mail-imap-body_chars = Text handed over
cfg-mail-imap-default_account = Default account
cfg-mail-imap-idle_minutes = Renew IDLE (minutes)
cfg-mail-imap-learn_sent = Learn from sent mail
cfg-mail-imap-model_may_send = Send without asking
cfg-mail-imap-save_sent = Keep sent copies

## reflect
cfg-reflect-every_hours = Every (hours)
cfg-reflect-material_chars = Material size
cfg-reflect-max_proposals = Most changes
cfg-reflect-max_shift = Largest shift
cfg-reflect-min_samples = Samples needed
cfg-reflect-min_signals = Signals needed
cfg-reflect-review = Ask first
cfg-reflect-run_tokens = Token budget
cfg-reflect-task_steps = Steps worth learning
cfg-reflect-tune = Tune wake-ups
cfg-reflect-window_days = Look back (days)

## sip
cfg-sip-answer = Answer calls
cfg-sip-answer_after_seconds = Answer after (seconds)
cfg-sip-audio_port_first = First audio port
cfg-sip-audio_port_last = Last audio port
cfg-sip-audio_port_last-note = Last local port for audio.
cfg-sip-auth_user = Login name
cfg-sip-blocked = Never call
cfg-sip-confirm = Ask before calling
cfg-sip-language = Language
cfg-sip-max_minutes = Longest call (minutes)
cfg-sip-name = Caller name
cfg-sip-password = Password
cfg-sip-port = Signalling port
cfg-sip-proxy = Proxy
cfg-sip-register_seconds = Renew registration (seconds)
cfg-sip-ring_seconds = Give up after (seconds)
cfg-sip-server = Server
cfg-sip-settle_ms = Wait for last words (ms)
cfg-sip-user = User name

## call-pipecat
cfg-call-pipecat-announce = Say it is an AI
cfg-call-pipecat-command = Start command
cfg-call-pipecat-dir = Folder
cfg-call-pipecat-engine = Engine
cfg-call-pipecat-first_wait_seconds = Wait for them first (seconds)
cfg-call-pipecat-instructions = Phone instructions
cfg-call-pipecat-latency = Latency
cfg-call-pipecat-listen_key = Soniox key
cfg-call-pipecat-listen_url = Soniox address
cfg-call-pipecat-on_behalf_of = On behalf of
cfg-call-pipecat-port = Port
cfg-call-pipecat-quiet_seconds = Silence (seconds)
cfg-call-pipecat-quiet_times = Silences before hanging up
cfg-call-pipecat-reply_tokens = Longest turn
cfg-call-pipecat-share_profile = Use what it knows about you
cfg-call-pipecat-speak_key = Fish Audio key
cfg-call-pipecat-speak_url = Fish Audio address
cfg-call-pipecat-start = Start the program
cfg-call-pipecat-token = Program token
cfg-call-pipecat-uv = uv program
cfg-call-pipecat-voice = Voice
cfg-call-pipecat-voice_model = Voice model

## notify-ntfy
cfg-notify-ntfy-topic = Topic
cfg-notify-ntfy-server = Server
cfg-notify-ntfy-token = Access token
cfg-notify-ntfy-least = From urgency

## notify-telegram
cfg-notify-telegram-token = Bot token
cfg-notify-telegram-chat = Chat
cfg-notify-telegram-least = From urgency
cfg-notify-telegram-api = Bot API address

## script-host
cfg-script-host-scripts = Scripts
cfg-script-host-memory_mb = Memory per script (MB)
cfg-script-host-seconds = Time limit (seconds)

## external-agent
cfg-external-agent-agents = Agents
cfg-external-agent-minutes = Minutes one task may take
cfg-external-agent-idle_minutes = Minutes before an unused agent is closed

## sync
cfg-sync-storage = Storage
cfg-sync-folder = Folder
cfg-sync-webdav_url = WebDAV address
cfg-sync-webdav_user = WebDAV user name
cfg-sync-webdav_password = WebDAV password
cfg-sync-device_name = This device's name
cfg-sync-minutes = Minutes between syncs
cfg-sync-skip = Not carried

## audio-device
cfg-audio-device-input = Microphone
cfg-audio-device-output = Speaker

## mcp-client
cfg-mcp-client-call_seconds = Tool time limit (seconds)
cfg-mcp-client-check_seconds = Check every (seconds)
cfg-mcp-client-result_chars = Answer length
cfg-mcp-client-retry_seconds = Longest retry wait (seconds)
cfg-mcp-client-servers = Services

## The parts themselves
part-models = Model gateway
part-models-local = Models on this device
part-config = Settings
part-judge = Judge
part-context = Context
part-memory = Memory
part-skills = Skills
part-notify = Notifications
part-agent = Assistant runs
part-scheduler = Scheduled tasks
part-wake = New mail checks
part-mail-imap = Mail
part-reflect = Reflection
part-sip = Phone line
part-call-pipecat = Call voice
part-audio-device = Sound devices
part-sync = Other devices
part-external-agent = Outside agents
part-script-host = Scripts
part-notify-ntfy = Push to phone (ntfy)
part-notify-telegram = Push to phone (Telegram)
part-mcp-client = Connected tools
