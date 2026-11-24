# 詳細設定フォームの項目：cfg-<プラグイン>-<パス> が名前、cfg-<プラグイン>-<パス>-note が説明。

## models
cfg-models-models = 役割ごとのモデル
cfg-models-models-note = 役割：`chat`、`wake`、`reflect`、`compact`、`judge`、`call`。載っていない役割は `chat` が受け持ちます。
cfg-models-prices = 料金
cfg-models-prices-note = 100 万トークンあたりの米ドル。`<provider>/<model>` ごと。費用の記録に使います。
cfg-models-providers = モデルサービス
cfg-models-providers-note = サービスごとのプロトコル、アドレス、場所。
cfg-models-retries = 再試行
cfg-models-retries-note = 一時的な失敗（レート制限、タイムアウト）のあとに試し直す回数。
cfg-models-timeout_seconds = 制限時間（秒）
cfg-models-timeout_seconds-note = 1 回の呼び出しを待つ最長の秒数。

## models-local
cfg-models-local-catalog = カタログ
cfg-models-local-catalog-note = 選べるモデル。それぞれアドレス上の GGUF ファイル 1 つとそのチェックサム。
cfg-models-local-dir = フォルダー
cfg-models-local-dir-note = モデルファイルを置くフォルダー。アプリが設定します。ほかの `.gguf` ファイルを置くとそれも選べます。
cfg-models-local-keep_minutes = 読み込んだままにする（分）
cfg-models-local-keep_minutes-note = 最後に使ってからモデルをメモリーに残す分数。
cfg-models-local-max_tokens = 最長の回答
cfg-models-local-max_tokens-note = 呼び出し側が上限を決めないときの回答の最大トークン数。
cfg-models-local-threads = スレッド数
cfg-models-local-threads-note = 回答に使うスレッド数。0：端末のコア数の半分。
cfg-models-local-window = コンテキスト長
cfg-models-local-window-note = モデルを動かすときのコンテキスト（トークン）。大きいほど会話を多く覚え、メモリーも多く使います。

## judge
cfg-judge-api_key = キー
cfg-judge-api_key-note = 判定サービスのアクセスキー。
cfg-judge-backend = 判定方式
cfg-judge-backend-note = 「いま知らせるべきか」に答えるもの：`jev`、`model`（モデルゲートウェイの役割）、`local`（アプリ内のモデル）。
cfg-judge-base_url = アドレス
cfg-judge-base_url-note = `jev`：System One API のアドレス。`/v1/systemone` は付けません。
cfg-judge-location = 場所
cfg-judge-mine = 自分のサーバー
cfg-judge-mine-note = `jev`：インターネット上のアドレスでも自分で運用しているサーバーならオンに。それ以外は、この端末か LAN 内のアドレスだけをセルフホストとみなします。
cfg-judge-location-note = `jev`：サーバーの場所。セルフホストと端末内のプライバシーモードで使えるかが決まります。
cfg-judge-model = モデル
cfg-judge-model-note = `jev`：モデル名。`local`：アプリ内モデルの名前。
cfg-judge-questions_per_request = 1 回の質問数
cfg-judge-questions_per_request-note = 1 回のリクエストで送る質問の数。超えた分は分けて送ります。
cfg-judge-retries = 再試行
cfg-judge-retries-note = サーバーが混んでいるときに試し直す回数。
cfg-judge-role = 役割
cfg-judge-role-note = `model`：答えるゲートウェイの役割。
cfg-judge-timeout_ms = 制限時間（ミリ秒）
cfg-judge-timeout_ms-note = 1 回のリクエストを待つ最長のミリ秒数。

## context
cfg-context-batch_item_chars = バッチでの項目の長さ
cfg-context-batch_item_chars-note = バッチ実行で各項目のテキストを見せる文字数。
cfg-context-compact_at = 要約を始める割合
cfg-context-compact_at-note = 会話が使える領域のこの割合を占めたら、古いやり取りを要約にまとめます……
cfg-context-compact_to = 要約後の割合
cfg-context-compact_to-note = ……この割合まで。
cfg-context-default_window = 既定のコンテキスト長
cfg-context-default_window-note = モデルゲートウェイが説明しない役割に仮定するコンテキスト長。
cfg-context-instructions = あなたの指示
cfg-context-instructions-note = アシスタントへの常設の指示を、あなたの言葉で。
cfg-context-item_chars = 新着確認時の項目の長さ
cfg-context-item_chars-note = 新着確認で項目のテキストを見せる文字数。
cfg-context-name = アシスタントの名前
cfg-context-name-note = アシスタントが名乗る名前。
cfg-context-sections = プロンプトの節
cfg-context-sections-note = プロンプトに節を加える機能。`stable` の節はほとんど変わらずキャッシュ部分に入り、ほかは毎回添えます。
cfg-context-spill_days = 退避したテキストの保存（日）
cfg-context-spill_days-note = コンテキストから外したテキストを読める日数。
cfg-context-unsure_below = 不確かとみなす値
cfg-context-unsure_below-note = 確信度がこれより低いと、判定が不確かだったとモデルに伝えます。

## memory
cfg-memory-entry_chars = 1 件の最大長
cfg-memory-entry_chars-note = 記憶 1 件の最大文字数。
cfg-memory-notes_chars = メモの容量
cfg-memory-notes_chars-note = メモに入る最大文字数。
cfg-memory-profile_chars = プロフィールの容量
cfg-memory-profile_chars-note = プロフィールに入る最大文字数。

## skills
cfg-skills-body_chars = スキル本文の最大長
cfg-skills-body_chars-note = スキル本文の最大文字数。
cfg-skills-description_chars = 説明の長さ
cfg-skills-description_chars-note = プロンプトに見せる説明の文字数。長いものはここで切ります。
cfg-skills-index_chars = スキル一覧の容量
cfg-skills-index_chars-note = プロンプト内のスキル一覧の文字数上限：有効なスキルの名前と説明。
cfg-skills-versions = 保存する版
cfg-skills-versions-note = スキルごとに残す以前の版の数。変更を元に戻すためのものです。

## notify
cfg-notify-body_chars = 本文の最大長
cfg-notify-body_chars-note = 本文の最大文字数。長すぎるものは断り、モデルに短くさせます。
cfg-notify-keep = 履歴の件数
cfg-notify-keep-note = 履歴に残す通知の数。

## agent
cfg-agent-budgets = トークン予算
cfg-agent-budgets-note = 呼び出し側が決めないときの、実行の種類ごとのトークン予算。
cfg-agent-deny = 使わせない機能
cfg-agent-deny-note = 実行の種類ごとにモデルから外す機能（`all` はすべての種類）。メール送信は既定で外し、下書きをあなたが確認します。
cfg-agent-digest_lines = バックグラウンドの記録
cfg-agent-digest_lines-note = チャットが見られるように残すバックグラウンドの行数。
cfg-agent-max_steps = ツールの最大回数
cfg-agent-max_steps-note = 1 回の実行でツールを呼ぶ最大の回数。
cfg-agent-only = 専用のツール一覧
cfg-agent-only-note = `tools` の代わりに専用のツール一覧を使う実行の種類。振り返りは変更を提案し、調べるだけです。
cfg-agent-reply_tokens = 最長の返答
cfg-agent-reply_tokens-note = 返答の最大トークン数。
cfg-agent-roles = 実行ごとのモデル
cfg-agent-roles-note = 実行の種類ごとのモデルの役割。
cfg-agent-tool_result_chars = ツール結果の長さ
cfg-agent-tool_result_chars-note = モデルが一度に見るツール結果の文字数。残りはハンドルで読めます。
cfg-agent-tools = 使える機能
cfg-agent-tools-note = モデルが呼べる機能。`mail.*` は `mail.` の下のすべてに当たります。

## scheduler
cfg-scheduler-late_after_minutes = 遅れとみなす時間（分）
cfg-scheduler-late_after_minutes-note = 予定よりこの分数以上遅れて動いた作業は遅れとみなします。
cfg-scheduler-max_tasks = 最大の作業数
cfg-scheduler-max_tasks-note = 同時に保てる作業の数。
cfg-scheduler-min_interval_minutes = 最短の繰り返し（分）
cfg-scheduler-min_interval_minutes-note = 繰り返す作業の最短間隔。毎回モデルが動きます。
cfg-scheduler-poll_seconds = 時計の確認（秒）
cfg-scheduler-poll_seconds-note = スケジューラーが時計を見直すまでの最長の秒数。端末のスリープや時刻変更に備えます。
cfg-scheduler-timezone = タイムゾーン
cfg-scheduler-timezone-note = 作業の時刻のタイムゾーン。`Asia/Tokyo` のような IANA 名。空：端末のタイムゾーン。

## wake
cfg-wake-batch_items = 1 回のバッチの件数
cfg-wake-batch_items-note = 1 回のバッチで扱う最大件数。残りは次に回します。
cfg-wake-focus = いまの関心
cfg-wake-focus-note = あなたがいま気にしていることを一文で。判定が読みます。
cfg-wake-level = 通知の水準
cfg-wake-level-note = ほかに指定がないときの通知の水準。
cfg-wake-levels = 水準ごとのしきい値
choice-quiet = 静か
choice-standard = 標準
choice-focused = 集中
choice-heightened = 警戒
choice-tls = TLS
choice-starttls = STARTTLS
choice-none = なし
choice-password = パスワード
choice-microsoft = Microsoft でサインイン
choice-google = Google でサインイン
choice-other = その他
choice-third-party = 他社のサービス
choice-self-hosted = 自分のサーバー
choice-device = この端末
choice-read = 読み取りのみ
choice-edit = ファイルの編集可
choice-all = すべて許可
choice-jev = Jev 判定モデル
choice-model = 汎用モデル
choice-local = 端末内のモデル
choice-folder = フォルダー
choice-webdav = WebDAV サーバー
choice-openai = OpenAI 互換
choice-anthropic = Anthropic（Claude）
choice-gemini = Google Gemini
cfg-wake-levels-item-immediate = すぐ知らせるしきい値
cfg-wake-levels-item-immediate-note = すぐ見る必要がある確率がこの値（0–1）に達したらすぐ処理します。
cfg-wake-levels-item-batch = まとめに入れるしきい値
cfg-wake-levels-item-batch-note = この値（0–1）以上で上の値未満はまとめへ。それ未満は保存のみ。
cfg-wake-levels-item-watch = 見守りのしきい値
cfg-wake-levels-item-watch-note = 見守り中の事柄に一致する確率がこの値（0–1）に達したらすぐ処理します。
cfg-wake-levels-item-batch_minutes = まとめの間隔（分）
cfg-wake-levels-item-daily_tokens = 1 日の上限（トークン）
cfg-wake-levels-item-daily_tokens-note = 24 時間のモデル呼び出しの合計。超えると新しいことはまとめに回します。
settings-one-per-line = 1 行に 1 つ。
cfg-wake-levels-note = 水準ごとのしきい値。変える項目だけ書けば残りは既定のままです。アシスタントはあなたの反応からしきい値を調整しますが、1 日の予算は変えません。
cfg-wake-max_attempts = 最大の試行
cfg-wake-max_attempts-note = 項目が何回の実行で失敗したら保存したまま扱わなくなるか。
cfg-wake-max_watches = 最大の見張り数
cfg-wake-max_watches-note = 同時に有効な見張りの数。
cfg-wake-priors = 差出人ごとの補正
cfg-wake-priors-note = キーを含む差出人の P(いま) に足す値。反応から学び、小さく保ちます。
cfg-wake-question = 常設の質問
cfg-wake-question-note = 判定がすべての項目に答える決まった質問。
cfg-wake-rules = ルール
cfg-wake-rules-note = 差出人ごとの扱い。
cfg-wake-rules-blocked = ブロックした差出人
cfg-wake-rules-blocked-note = 誰にも聞かずに保存だけする差出人。
cfg-wake-rules-judge_bulk = メーリングリストも判定
cfg-wake-rules-judge_bulk-note = メーリングリストのメールも判定に聞きます。オフ：見張りがない限り未読のまま保存します。
cfg-wake-rules-vip = 重要な差出人
cfg-wake-rules-vip-note = メインモデルがいつもすぐ読む差出人。
cfg-wake-run_tokens = 1 回の予算
cfg-wake-run_tokens-note = 新着確認またはまとめ 1 回のトークン予算。
cfg-wake-sources = 入力元
cfg-wake-sources-note = 中身を検討する項目として扱うトピック。
cfg-wake-state_chars = 判定が読む長さ
cfg-wake-state_chars-note = 判定が読む項目のテキストの文字数。
cfg-wake-watch_days = 見張りの日数
cfg-wake-watch_days-note = 終わりを決めないときに見張りが続く日数。

## mail-imap
cfg-mail-imap-accounts = アカウント
cfg-mail-imap-accounts-note = 見張って送信にも使うメールアカウント。
cfg-mail-imap-backfill = 最初に読む既存メール
cfg-mail-imap-backfill-note = アカウントに初めてつないだとき、最新の既存メールをこの件数だけ渡します。0：その後に届くメールだけ。
cfg-mail-imap-body_chars = 渡す本文の長さ
cfg-mail-imap-body_chars-note = 新しいメールごとに渡す本文の文字数。
cfg-mail-imap-default_account = 既定のアカウント
cfg-mail-imap-default_account-note = 指定がないときに新しいメールを送るアカウント。空：最初のアカウント。
cfg-mail-imap-idle_minutes = IDLE の更新（分）
cfg-mail-imap-idle_minutes-note = IDLE をこの分ごとに更新します。サーバーは 30 分で IDLE を切ります。
cfg-mail-imap-learn_sent = 送信済みから学ぶ
cfg-mail-imap-learn_sent-note = 最新の送信済みメールをこの件数だけ一度読み、よく書く相手を覚えます。0：オフ。
cfg-mail-imap-model_may_send = 確認なしで送信
cfg-mail-imap-model_may_send-note = 下書きを一通ずつ確認しなくても、アシスタントにメールを送らせます。
cfg-mail-imap-save_sent = 送信済みに保存
cfg-mail-imap-save_sent-note = サーバーが示す送信済みフォルダーにコピーを残します。

## reflect
cfg-reflect-every_hours = 間隔（時間）
cfg-reflect-every_hours-note = 振り返りの間の時間数。0：頼まれたときだけ。
cfg-reflect-material_chars = 材料の長さ
cfg-reflect-material_chars-note = 振り返りに渡す材料の文字数。
cfg-reflect-max_proposals = 最大の変更数
cfg-reflect-max_proposals-note = 1 回の振り返りでできる変更の数。
cfg-reflect-max_shift = 最大のずれ
cfg-reflect-max_shift-note = 通知のしきい値が調整開始時から動ける最大の幅。
cfg-reflect-min_samples = 必要な件数
cfg-reflect-min_samples-note = 通知のしきい値を動かす前に必要な判定済みの回数。
cfg-reflect-min_signals = 必要な合図
cfg-reflect-min_signals-note = モデルに聞く前に必要な異議と複数手順の作業の数。
cfg-reflect-review = 先に確認
cfg-reflect-review-note = まず確認します：提案はあなたの承認を待ってから効きます。
cfg-reflect-run_tokens = トークン予算
cfg-reflect-run_tokens-note = 振り返り 1 回のトークン予算。0：モデルに聞きません。
cfg-reflect-task_steps = 学ぶ価値のある手順数
cfg-reflect-task_steps-note = 手順を学ぶ価値がある作業とみなすツール呼び出しの数。
cfg-reflect-tune = 通知のしきい値を調整
cfg-reflect-tune-note = これまでの通知の結果から、いつ知らせるかを調整します。
cfg-reflect-window_days = 振り返る日数
cfg-reflect-window_days-note = 計算で振り返る日数。

## sip
cfg-sip-answer = 電話に出る
cfg-sip-answer-note = この番号への電話にアシスタントが出ます。あなたのアシスタントだと名乗り、伝言を受けます。オフ：鳴り終わるまで待ち、不在着信になります。
cfg-sip-answer_after_seconds = 応答までの時間（秒）
cfg-sip-answer_after_seconds-note = 着信がこの秒数鳴ってからアシスタントが出ます。
cfg-sip-audio_port_first = 音声ポートの最初
cfg-sip-audio_port_first-note = 音声に使うローカルポートの最初。0：空いている任意のポート。
cfg-sip-audio_port_last = 音声ポートの最後
cfg-sip-audio_port_last-note = 音声に使うローカルポートの最後。
cfg-sip-auth_user = ログイン名
cfg-sip-auth_user-note = サービスのログイン名がユーザー名と違うとき。
cfg-sip-blocked = 発信しない番号
cfg-sip-blocked-note = 発信しない番号。ダイヤルする形で書きます。既定は緊急番号：アシスタントが話す相手ではありません。
cfg-sip-confirm = 発信前に確認
cfg-sip-confirm-note = アシスタントが電話をかける前に毎回確認します。オフ：すぐにかけます。
cfg-sip-language = 言語
cfg-sip-language-note = 通話で指定がないときにこの回線で話す言語（`ja`、`zh-CN`、`en`…）。空：アプリの言語。
cfg-sip-max_minutes = 最長の通話（分）
cfg-sip-max_minutes-note = 何を話していても、この分数で電話を切ります。
cfg-sip-name = 表示名
cfg-sip-name-note = 相手に見える名前（回線が伝える場合）。
cfg-sip-password = パスワード
cfg-sip-password-note = アカウントのパスワード。秘密情報の保管庫に入れ、設定には書きません。
cfg-sip-port = シグナリングのポート
cfg-sip-port-note = シグナリングに使うローカルポート。0：空いている任意のポート。
cfg-sip-proxy = プロキシ
cfg-sip-proxy-note = すべてをサーバー自身ではなくこのアドレス（`host:port`）経由で送ります。
cfg-sip-register_seconds = 登録の更新（秒）
cfg-sip-register_seconds-note = この秒ごとに登録を更新します。
cfg-sip-ring_seconds = 呼び出しをやめる（秒）
cfg-sip-ring_seconds-note = 誰も出ない電話をこの秒数であきらめます。
cfg-sip-server = サーバー
cfg-sip-server-note = 電話サービスのサーバー。例：`sip.example.net`、`sip.example.net:5060`。空：電話回線なし。
cfg-sip-settle_ms = 最後の言葉を待つ（ミリ秒）
cfg-sip-settle_ms-note = 通話が終わってから、書き起こしの最後の言葉をこのミリ秒だけ待って渡します。
cfg-sip-user = ユーザー名
cfg-sip-user-note = そのサービスでのアカウントのユーザー名または番号。

## call-pipecat
cfg-call-pipecat-announce = AI であると伝える
cfg-call-pipecat-announce-note = 毎回の通話の最初に、AI アシスタントが話していると伝えます。
cfg-call-pipecat-command = 起動コマンド
cfg-call-pipecat-command-note = 音声プログラムを起動する別のコマンド。`dir` で実行し、`{"{"}port{"}"}` は置き換えます。
cfg-call-pipecat-dir = フォルダー
cfg-call-pipecat-dir-note = 音声プログラムを展開し、環境を置くフォルダー。アプリが設定します。
cfg-call-pipecat-engine = エンジン
cfg-call-pipecat-engine-note = 話すもの：`program` はアプリの横で動く音声プログラム（Pipecat、デスクトップ）、`native` はアプリに組み込んだエンジン（スマートフォンではこれだけ）。
cfg-call-pipecat-first_wait_seconds = 相手を待つ（秒）
cfg-call-pipecat-first_wait_seconds-note = かけた電話がつながってから、相手が先に話すのを待つ秒数。
cfg-call-pipecat-instructions = 電話での指示
cfg-call-pipecat-instructions-note = 電話でアシスタントが守るそのほかのこと。
cfg-call-pipecat-latency = 遅延モード
cfg-call-pipecat-latency-note = Fish Audio の遅延モード：`balanced` は `normal` より早く話し始めます。
cfg-call-pipecat-listen_key = Soniox のキー
cfg-call-pipecat-listen_key-note = Soniox のキー：相手の話を文字にします。
cfg-call-pipecat-listen_url = Soniox のアドレス
cfg-call-pipecat-listen_url-note = Soniox のリアルタイムサービスの別のアドレス（自分の中継）。
cfg-call-pipecat-on_behalf_of = 代理する人
cfg-call-pipecat-on_behalf_of-note = 誰のアシスタントか。電話で言うとおりに（「田中美緒」）。
cfg-call-pipecat-port = ポート
cfg-call-pipecat-port-note = 音声プログラムがつなぐループバックのポート。0：空いている任意のポート。
cfg-call-pipecat-quiet_seconds = 沈黙（秒）
cfg-call-pipecat-quiet_seconds-note = 誰も話さずにこの秒数たつと、アシスタントが話しかけます。
cfg-call-pipecat-quiet_times = 切るまでの沈黙の回数
cfg-call-pipecat-quiet_times-note = それが続けてこの回数になると通話を終えます。
cfg-call-pipecat-reply_tokens = 1 回の最長
cfg-call-pipecat-reply_tokens-note = 1 回の返答の最大トークン数。
cfg-call-pipecat-share_profile = あなたについての記憶を使う
cfg-call-pipecat-share_profile-note = 通話でアシスタントが覚えているあなたのことを使わせます。
cfg-call-pipecat-speak_key = Fish Audio のキー
cfg-call-pipecat-speak_key-note = Fish Audio のキー：アシスタントの言葉を声にします。
cfg-call-pipecat-speak_url = Fish Audio のアドレス
cfg-call-pipecat-speak_url-note = Fish Audio のライブ音声サービスの別のアドレス。
cfg-call-pipecat-start = プログラムを起動
cfg-call-pipecat-start-note = 音声プログラムを起動します。開発で手動で起動するときはオフ。
cfg-call-pipecat-token = プログラムの合言葉
cfg-call-pipecat-token-note = 音声プログラムが接続時に示す合言葉。空：起動ごとに新しく作ります。
cfg-call-pipecat-uv = uv プログラム
cfg-call-pipecat-uv-note = それを動かす `uv` プログラム。空：パス上のもの。
cfg-call-pipecat-voice = 声
cfg-call-pipecat-voice-note = 話す声：Fish Audio の声の id。空：Fish Audio の既定の声。
cfg-call-pipecat-voice_model = 音声モデル
cfg-call-pipecat-voice_model-note = Fish Audio のモデル。

## notify-ntfy
cfg-notify-ntfy-topic = トピック
cfg-notify-ntfy-topic-note = スマートフォンの ntfy アプリが購読するトピック。空欄：オフ。ntfy.sh ではトピックを知っている人は誰でも読めるので、長くランダムな名前にしてください。
cfg-notify-ntfy-server = サーバー
cfg-notify-ntfy-server-note = ntfy サーバー。
cfg-notify-ntfy-token = アクセストークン
cfg-notify-ntfy-token-note = サーバーが求める場合に入力します。シークレットストアに保存されます。
cfg-notify-ntfy-least = 最低の緊急度
cfg-notify-ntfy-least-note = この緊急度以上の通知だけを送ります。

## notify-telegram
cfg-notify-telegram-token = ボットのトークン
cfg-notify-telegram-token-note = @BotFather から受け取ったボットのトークン。シークレットストアに保存されます。
cfg-notify-telegram-chat = チャット
cfg-notify-telegram-chat-note = ボットが書き込むチャット：あなたとボットのチャット。空欄：オフ。
cfg-notify-telegram-least = 最低の緊急度
cfg-notify-telegram-least-note = この緊急度以上の通知だけを送ります。
cfg-notify-telegram-api = Bot API のアドレス
cfg-notify-telegram-api-note = Telegram Bot API のアドレス。

## script-host
cfg-script-host-scripts = スクリプト
cfg-script-host-memory_mb = スクリプトごとのメモリ（MB）
cfg-script-host-seconds = 時間の上限（秒）
cfg-script-host-scripts-note = 名前（英数字、_、-）ごとのスクリプト。「スクリプト」の欄で編集するほうが簡単です。
cfg-script-host-memory_mb-note = 1 つのスクリプトが使えるメモリ（MB）。
cfg-script-host-seconds-note = 1 回のツール呼び出しやイベントにかけられる最長の時間（秒）。

## external-agent
cfg-external-agent-agents = エージェント
cfg-external-agent-agents-note = 名前ごとの外部エージェント：プログラム、引数、フォルダー、許可。
cfg-external-agent-minutes = 1 つのタスクの制限時間（分）
cfg-external-agent-minutes-note = 過ぎるとタスクは取り消されます。
cfg-external-agent-idle_minutes = 使われないときに閉じるまで（分）
cfg-external-agent-idle_minutes-note = この間タスクがなければプログラムを閉じ、そのセッションも終わります。

## sync
cfg-sync-storage = ストレージ
cfg-sync-storage-note = 保管庫の場所。
cfg-sync-folder = フォルダー
cfg-sync-folder-note = フォルダーに保存するときのフォルダー。
cfg-sync-webdav_url = WebDAV のアドレス
cfg-sync-webdav_url-note = WebDAV に保存するときの、そのフォルダーのアドレス。
cfg-sync-webdav_user = WebDAV のユーザー名
cfg-sync-webdav_user-note = WebDAV サーバーのユーザー名。
cfg-sync-webdav_password = WebDAV のパスワード
cfg-sync-webdav_password-note = シークレットストアに保存されます。
cfg-sync-device_name = このデバイスの名前
cfg-sync-device_name-note = ほかのデバイスに表示される名前。
cfg-sync-minutes = 同期の間隔（分）
cfg-sync-minutes-note = 同期と同期の間の分数。変更があれば早めに同期します。0：頼まれたときだけ。
cfg-sync-skip = 同期しないもの
cfg-sync-skip-note = ほかのデバイスに持っていかないもの：memory、skills。

## audio-device
cfg-audio-device-input = マイク
cfg-audio-device-output = スピーカー

## mcp-client
cfg-mcp-client-call_seconds = ツールの制限時間（秒）
cfg-mcp-client-call_seconds-note = ツールの呼び出しをこの秒数であきらめます。
cfg-mcp-client-check_seconds = 確認の間隔（秒）
cfg-mcp-client-check_seconds-note = つながっているサービスにまだあるかを聞く間隔。
cfg-mcp-client-result_chars = 回答の長さ
cfg-mcp-client-result_chars-note = アシスタントに渡すツールの回答の文字数。残りは切ります。
cfg-mcp-client-retry_seconds = 再接続の最長間隔（秒）
cfg-mcp-client-retry_seconds-note = つながらないサービスに試し直すまでの最長の秒数。
cfg-mcp-client-servers = サービス
cfg-mcp-client-servers-note = アシスタントがツールを使える MCP サービス。

## 各部分
part-models = モデルゲートウェイ
part-models-local = 端末内のモデル
part-config = 設定
part-judge = 判定
part-context = コンテキスト
part-memory = 記憶
part-skills = スキル
part-notify = 通知
part-agent = アシスタントの実行
part-scheduler = 予定した作業
part-wake = 新着の確認
part-mail-imap = メール
part-reflect = 振り返り
part-sip = 電話回線
part-call-pipecat = 通話の音声
part-audio-device = 音声デバイス
part-sync = ほかのデバイス
part-external-agent = 外部エージェント
part-script-host = スクリプト
part-notify-ntfy = スマートフォンへ通知（ntfy）
part-notify-telegram = スマートフォンへ通知（Telegram）
part-mcp-client = 接続したツール
