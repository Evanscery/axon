# 詳細設定フォーム：cfg-<モジュール>-<パス> は名前、-note は説明。choice-* は選択肢、part-* はモジュール名。

## models
cfg-models-models = 用途別のモデル
cfg-models-models-note = チャット、新着の確認、自動調整、文脈の圧縮などに使うモデル。未設定の用途はチャットのモデルを使います。
cfg-models-models-item-provider = サービス
cfg-models-models-item-model = モデル名
cfg-models-models-item-window = 文脈の長さ（トークン）
cfg-models-models-item-window-note = 0：サービスの既定値。
cfg-models-models-item-temperature = ランダム性
cfg-models-models-item-temperature-note = 0–2。高いほど多様。空欄：サービスの既定値。
cfg-models-providers = モデルサービス
cfg-models-providers-note = 各サービスのインターフェース、アドレス、キー。
cfg-models-providers-item-protocol = インターフェース
cfg-models-providers-item-base_url = アドレス
cfg-models-providers-item-base_url-note = 空欄：サービスの公式アドレス。
cfg-models-providers-item-api_key = API キー
cfg-models-providers-item-api_key-note = この端末にのみ暗号化して保存。
cfg-models-providers-item-location = サービスの場所
cfg-models-providers-item-location-note = プライバシーモードで使えるかを決めます。
cfg-models-providers-item-mine = 自前のサーバー
cfg-models-providers-item-mine-note = 公開アドレス上の自前サーバーならオン。端末内と LAN のアドレスは自動で自前扱い。
cfg-models-retries = 再試行回数
cfg-models-retries-note = レート制限やタイムアウトなど一時的なエラーの再試行回数。
cfg-models-timeout_seconds = タイムアウト（秒）
cfg-models-timeout_seconds-note = 1 回の呼び出しの最長待ち時間。
cfg-models-prices = モデル料金
cfg-models-prices-note = 100 万トークンあたりの米ドル。利用額の集計に使います。
cfg-models-prices-item-input = 入力
cfg-models-prices-item-output = 出力
cfg-models-prices-item-cached = キャッシュ済み入力

## models-local
cfg-models-local-window = 文脈の長さ（トークン）
cfg-models-local-window-note = 長いほど多く読め、メモリも多く使います。
cfg-models-local-threads = スレッド数
cfg-models-local-threads-note = 0：プロセッサコア数の半分。
cfg-models-local-keep_minutes = 読み込んだままにする時間（分）
cfg-models-local-keep_minutes-note = 最後の利用後にメモリに残す時間。
cfg-models-local-max_tokens = 回答の上限（トークン）

## judge
cfg-judge-backend = 判定の方式
cfg-judge-backend-note = 新着が急ぎかを判定するモデル。
cfg-judge-base_url = 判定サービスのアドレス
cfg-judge-base_url-note = Jev 判定モデルのみ。
cfg-judge-model = 判定モデル名
cfg-judge-api_key = 判定サービスのキー
cfg-judge-api_key-note = この端末にのみ暗号化して保存。
cfg-judge-location = サービスの場所
cfg-judge-location-note = プライバシーモードで使えるかを決めます。
cfg-judge-mine = 自前のサーバー
cfg-judge-mine-note = 公開アドレス上の自前サーバーならオン。端末内と LAN のアドレスは自動で自前扱い。
cfg-judge-timeout_ms = タイムアウト（ミリ秒）
cfg-judge-retries = 再試行回数
cfg-judge-retries-note = サービスが混雑しているときの再試行回数。

## context
cfg-context-name = アシスタント名
cfg-context-instructions = 常設の指示
cfg-context-instructions-note = すべての会話とバックグラウンドの処理で守られます。
cfg-context-compact_at = 圧縮を始める割合
cfg-context-compact_at-note = 会話が文脈の長さのこの割合（0–1）に達すると、古いやり取りを要約にまとめます。
cfg-context-compact_to = 圧縮後の割合
cfg-context-compact_to-note = 圧縮後に会話が占める割合（0–1）。

## memory
cfg-memory-profile_chars = ユーザー像の容量（文字）
cfg-memory-notes_chars = 実行メモの容量（文字）
cfg-memory-entry_chars = 1 件の上限（文字）

## skills
cfg-skills-body_chars = スキル本文の上限（文字）
cfg-skills-versions = 保持するバージョン数
cfg-skills-versions-note = スキルごとに残す旧版。変更の取り消しに使います。

## notify
cfg-notify-keep = 保持するお知らせの件数

## agent
cfg-agent-budgets = 1 回の実行の上限（トークン）
cfg-agent-budgets-note = 実行の種類ごとのトークン上限。達すると止まります。
cfg-agent-max_steps = ツール呼び出しの上限回数
cfg-agent-max_steps-note = 1 回の実行でツールを呼べる最多の回数。
cfg-agent-reply_tokens = 返信の上限（トークン）

## scheduler
cfg-scheduler-timezone = タイムゾーン
cfg-scheduler-timezone-note = 例：Asia/Tokyo。空欄：端末のタイムゾーン。
cfg-scheduler-min_interval_minutes = 最短の繰り返し間隔（分）
cfg-scheduler-min_interval_minutes-note = 実行のたびにモデルを呼び出します。
cfg-scheduler-max_tasks = タスク数の上限

## wake
cfg-wake-level = 通知レベル
cfg-wake-focus = 現在の注目点
cfg-wake-focus-note = 最近気にかけていることを一文で。緊急度の判定に使います。
cfg-wake-levels = レベルごとのしきい値
cfg-wake-levels-note = 反応に応じて自動調整されます。1 日の上限は変わりません。
cfg-wake-levels-item-immediate = すぐ通知するしきい値
cfg-wake-levels-item-immediate-note = 緊急度（0–1）がこの値以上ならすぐ通知。
cfg-wake-levels-item-batch = まとめのしきい値
cfg-wake-levels-item-batch-note = この値からすぐ通知のしきい値までは、まとめへ。それ未満は保存のみ。
cfg-wake-levels-item-watch = 注目一致のしきい値
cfg-wake-levels-item-watch-note = 注目事項との一致度（0–1）がこの値以上ならすぐ通知。
cfg-wake-levels-item-batch_minutes = まとめの間隔（分）
cfg-wake-levels-item-daily_tokens = 1 日の上限（トークン）
cfg-wake-levels-item-daily_tokens-note = 24 時間のモデル呼び出しの合計。超えると新着はまとめに回ります。
cfg-wake-rules = 差出人のルール
cfg-wake-rules-blocked = ブロックした差出人
cfg-wake-rules-blocked-note = 新着は保存のみ。判定も通知もしません。
cfg-wake-rules-vip = 重要な差出人
cfg-wake-rules-vip-note = 新着は常にメインのモデルがすぐ読みます。
cfg-wake-rules-judge_bulk = 一斉送信メールも判定
cfg-wake-rules-judge_bulk-note = オフ：一斉送信やメルマガは注目事項に一致しない限り保存のみ。
cfg-wake-run_tokens = 1 回の処理の上限（トークン）
cfg-wake-batch_items = 1 回のまとめの上限件数
cfg-wake-watch_days = 注目の既定日数
cfg-wake-max_watches = 注目の上限数

## mail-imap
cfg-mail-imap-default_account = 既定の送信アカウント
cfg-mail-imap-default_account-note = 空欄：最初のアカウント。
cfg-mail-imap-backfill = 初回に読む既存メール数
cfg-mail-imap-backfill-note = 0：以後に届くメールのみ。
cfg-mail-imap-learn_sent = 参考にする送信済みメール数
cfg-mail-imap-learn_sent-note = 一度読み、よく連絡する相手を把握します。0：オフ。
cfg-mail-imap-save_sent = 送信済みに保存
cfg-mail-imap-save_sent-note = サーバーの送信済みフォルダーに保存します。
cfg-mail-imap-model_may_send = 確認なしで送信
cfg-mail-imap-model_may_send-note = オン：下書きの確認なしでメールを送れます。

## reflect
cfg-reflect-review = 変更前に確認
cfg-reflect-review-note = 自動調整の提案は承認後に反映されます。
cfg-reflect-tune = 通知のしきい値を調整
cfg-reflect-tune-note = 過去の通知への反応にもとづいて調整します。
cfg-reflect-every_hours = 見直しの間隔（時間）
cfg-reflect-every_hours-note = 0：手動のときのみ。
cfg-reflect-window_days = 振り返る日数
cfg-reflect-run_tokens = 1 回の上限（トークン）
cfg-reflect-run_tokens-note = 0：モデルを呼ばず、しきい値のみ調整。
cfg-reflect-max_proposals = 1 回の提案の上限
cfg-reflect-min_samples = 調整に必要な件数
cfg-reflect-max_shift = しきい値の最大変化
cfg-reflect-max_shift-note = 調整開始時からの最大の変化量。

## sip
cfg-sip-server = SIP サーバー
cfg-sip-server-note = 例：sip.example.net。空欄：電話回線なし。
cfg-sip-user = ユーザー名または番号
cfg-sip-password = パスワード
cfg-sip-password-note = この端末にのみ暗号化して保存。
cfg-sip-auth_user = 認証ユーザー名
cfg-sip-auth_user-note = ユーザー名と異なる場合のみ。
cfg-sip-name = 表示名
cfg-sip-proxy = プロキシ
cfg-sip-proxy-note = host:port 形式。空欄：サーバーに直接接続。
cfg-sip-language = 通話の言語
cfg-sip-language-note = 空欄：アプリの言語。
cfg-sip-answer = AI が着信に応答
cfg-sip-answer-note = AI であると名乗り伝言を受けます。オフ：不在着信として記録。
cfg-sip-answer_after_seconds = 応答までの待ち時間（秒）
cfg-sip-confirm = 発信前に確認
cfg-sip-confirm-note = オフ：すぐに発信します。
cfg-sip-blocked = 発信しない番号
cfg-sip-blocked-note = 緊急番号は既定で含まれます。
cfg-sip-max_minutes = 通話の上限（分）
cfg-sip-ring_seconds = 応答がないときの待ち時間（秒）

## call-pipecat
cfg-call-pipecat-listen_key = Soniox キー
cfg-call-pipecat-listen_key-note = 音声の文字起こし用。この端末にのみ暗号化して保存。
cfg-call-pipecat-speak_key = Fish Audio キー
cfg-call-pipecat-speak_key-note = 音声合成用。この端末にのみ暗号化して保存。
cfg-call-pipecat-voice = 声
cfg-call-pipecat-voice-note = Fish Audio の声の ID。空欄：既定の声。
cfg-call-pipecat-voice_model = 音声モデル
cfg-call-pipecat-on_behalf_of = 代理する人
cfg-call-pipecat-on_behalf_of-note = 通話で名乗るときの呼び方。例：田中美緒。
cfg-call-pipecat-announce = AI であることを伝える
cfg-call-pipecat-announce-note = 通話の冒頭で毎回伝えます。
cfg-call-pipecat-instructions = 通話の指示
cfg-call-pipecat-share_profile = 通話でユーザー像を使う
cfg-call-pipecat-reply_tokens = 1 回の発話の上限（トークン）
cfg-call-pipecat-first_wait_seconds = 相手が話し出すまで待つ時間（秒）
cfg-call-pipecat-quiet_seconds = 沈黙後に話し出すまで（秒）
cfg-call-pipecat-quiet_times = 切断までの沈黙の回数

## notify-ntfy
cfg-notify-ntfy-topic = トピック
cfg-notify-ntfy-topic-note = スマートフォンの ntfy アプリが購読するトピック。知っていれば誰でも読めるため、長いランダムな名前に。空欄：オフ。
cfg-notify-ntfy-server = サーバー
cfg-notify-ntfy-token = アクセストークン
cfg-notify-ntfy-token-note = サーバーが求める場合のみ。この端末にのみ暗号化して保存。
cfg-notify-ntfy-least = 通知する範囲

## notify-telegram
cfg-notify-telegram-token = ボットのトークン
cfg-notify-telegram-token-note = @BotFather から取得。この端末にのみ暗号化して保存。
cfg-notify-telegram-chat = チャット ID
cfg-notify-telegram-chat-note = 空欄：オフ。
cfg-notify-telegram-least = 通知する範囲

## script-host
cfg-script-host-memory_mb = スクリプトごとのメモリ上限（MB）
cfg-script-host-seconds = 1 回の実行の制限時間（秒）

## external-agent
cfg-external-agent-minutes = タスクごとの制限時間（分）
cfg-external-agent-idle_minutes = 待機で終了（分）
cfg-external-agent-idle_minutes-note = タスクがない状態がこの時間続くと終了します。

## sync
cfg-sync-device_name = 端末名
cfg-sync-device_name-note = ほかの端末に表示されます。
cfg-sync-minutes = 同期の間隔（分）
cfg-sync-minutes-note = 変更があれば早めに同期。0：手動のみ。
cfg-sync-skip = 同期しない内容
cfg-sync-skip-note = 1 行に 1 つ：memory（記憶）、skills（スキル）。

## audio-device
cfg-audio-device-input = マイク
cfg-audio-device-input-note = 空欄：システムの既定。
cfg-audio-device-output = スピーカー
cfg-audio-device-output-note = 空欄：システムの既定。

## mcp-client
cfg-mcp-client-call_seconds = ツールのタイムアウト（秒）
cfg-mcp-client-call_seconds-note = 1 回のツール呼び出しの最長待ち時間。

## 选项 / choices
choice-quiet = 静か
choice-standard = 標準
choice-focused = 注目
choice-heightened = 厳戒
choice-tls = TLS
choice-starttls = STARTTLS
choice-none = なし
choice-password = パスワード
choice-microsoft = Microsoft アカウント
choice-google = Google アカウント
choice-other = その他
choice-third-party = 他社のクラウド
choice-self-hosted = 自前のサーバー
choice-device = この端末
choice-read = 読み取りのみ
choice-edit = ファイル編集可
choice-all = すべて許可
choice-jev = Jev 判定モデル
choice-model = 汎用モデル
choice-local = 端末内モデル
choice-folder = フォルダー
choice-webdav = WebDAV
choice-openai = OpenAI 互換
choice-anthropic = Anthropic
choice-gemini = Gemini
choice-urgent = 緊急のみ
choice-normal = 緊急と通常
choice-digest = すべて（まとめを含む）
choice-chat = チャット
choice-wake = 新着の処理
choice-batch = まとめ
choice-schedule = スケジュールタスク
choice-reflect = 自動調整
choice-compact = 文脈の圧縮
choice-judge = 緊急度の判定
choice-call = 通話
settings-one-per-line = 1 行に 1 つ。

## 模块 / modules
part-models = モデルサービス
part-models-local = 端末内モデル
part-config = 設定
part-judge = 緊急度の判定
part-context = 文脈
part-memory = 記憶
part-skills = スキル
part-notify = お知らせ
part-agent = 会話とタスクの実行
part-scheduler = スケジュールタスク
part-wake = 新着の処理
part-mail-imap = メール
part-reflect = 自動調整
part-sip = 電話回線
part-call-pipecat = 通話の音声
part-audio-device = オーディオ機器
part-sync = 端末間同期
part-external-agent = コーディングエージェント
part-script-host = スクリプト
part-notify-ntfy = スマホへの通知（ntfy）
part-notify-telegram = スマホへの通知（Telegram）
part-mcp-client = ツールサービス
