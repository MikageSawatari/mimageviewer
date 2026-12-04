# 5ch >>994: 動画アップスケールの「セグメント計画不一致」の調査依頼

2026-12-03。バックログ §1.984。関連する既存項目: §1.798 (packet 順と表示順の frame 番号)。

## 依頼

動画アップスケールが「セグメント計画不一致」で止まる報告について、まず原因を調べ、修正方針と検証範囲を提案してください。現時点では報告者のファイルが壊れているとは判断しません。収録版は未定で、今回の依頼で製品コードの修正・実アプリ起動・GPU 試験を行うようには指示していません。

関連する作業が進んでいる場合は、§1.798 と今回の調査の担当・変更範囲を先に照合し、同じ動画処理を二重に変更しないでください。

## 経緯

- スレ: <https://egg.5ch.io/test/read.cgi/software/1782419551/994>
- >>976 の動画アップスケールの質問に、>>977 で「ツール → この動画をアップスケール登録…」という既存のオフライン処理を案内しました。
- >>987 の一括登録の質問には、>>988 で「複数選択してもカーソル位置の 1 件だけが対象。1 件ずつ追加すれば複数を順次処理できる」と説明しました。複数選択での一括登録の改善は別の話です。
- >>994: 「何ファイルか仕掛けてたのですが最後のファイルが、セグメント計画不一致になってました。2x最高品質です」
- 「最後のファイル」はキュー内の動画を指すと読めます。動画の最後のセグメントで失敗した、とはまだ分かりません。使用版・ファイル形式・長さ・再試行や設定変更の有無・実際の詳細エラーは不明です。
- 利用者は「フレーム数の見積もりと実際の処理数がずれている可能性があり、元動画の破損とは限らず、mIV 側の分割処理を調べる」という内容で返信する方針です。修正時期や原因の確定は約束していません。投稿済みかどうかはこの文書では未確認です。

## コードで確認したこと

行番号は動くため、関数名を基準に追ってください。以下は調査時の `src/video/upscale/job.rs` です。

1. `probe_video_info` (733 行付近): `stream.frames()` が無ければ、`duration_secs x avg_frame_rate` (無ければ `rate()` 等) を丸めた概算を `estimated_frames` にします。
2. `build_keyframe_snap_plan` / `scan_source_keyframes` (1576 / 1604 行付近): 映像 packet を数え、key の位置を記録します。`plan_segments_from_keyframes` は key が 2 個未満なら `None` です。
3. `ensure_plan` (1535 行付近): 上記の分割が使えない場合、概算の総数で有限の frame 範囲を作ります。総数自体が不明のときだけ `u64::MAX` の開いた範囲になります。
4. `encode_video_segment` / `receive_and_encode_frames` (2264 / 2511 行付近): 復号した frame を数え、指定した frame 番号の範囲だけ処理します。seek 後は実着地点を照合せず、`source_frame_index = planned.seek_start_frame` として始めます。
5. 逐次処理・分割 worker のどちらも、有限範囲の予定数と処理数が違えば `segment plan drift: planned ... frames, encoded ... frames` を返します (1077 / 1280 行付近)。逆に、概算が実数より少ないと、範囲外の残りが処理されないまま予定数に一致する可能性もあります。
6. `validate_manifest_matches_job` (1420 行付近): 前回の作業 manifest と、現在の time base・出力寸法・倍率・モデル・品質・出力方式が違う場合も `segment plan drift: ... changed ...` です。元ファイル自体の名前・大きさ・内容ハッシュが違う場合は別の `stale source` です。
7. `src/ui_dialogs/video_upscale.rs::failure_reason_from_error_text` はこれらをまとめて `PlanDrift` にします。失敗の詳細は `poll_video_upscale_running_result` が `[VideoUpscale] task failed: ...` とログに残します (565 行付近)。画面の短い表示だけでは分岐を区別できません。

別途、§1.798 は key の packet 順の番号を表示順の番号として使っている問題候補です。open GOP の MPEG-2 TS で両者が違う独立 probe の記録があります。今回の概算の候補とは分け、関連する seek の設計 (`docs/mpeg-keyframe-seek-plan.md`) §3.2 とも照合してください。

## 既に確認した素材と測定

### 主素材

`C:\home\mimageviewer\target\forum-994-investigation-20261203\valid-variable-timing-mpeg2.ts`

- 78,208 bytes。
- SHA-256: `E7ECF35C8A6EDED914184837B289D56AE26BBB217DB149CB4B6370C5F2725D4C`。
- 人物・実データを含まない、64 x 64 の合成画像による動画です。後半の timestamp を 1 秒遅らせ、フレーム間隔の長い箇所を作っています。
- `target` 配下なので追跡されず、clean で消え得ます。以下のコマンドを正本として、別 PC では新しい検証用ディレクトリに再生成してください。FFmpeg の版などで bytes / hash が変わる場合は、下表の条件を再確認します。

観測者はこの 5ch 担当 Codex です。PATH の **FFmpeg / ffprobe CLI 9.0.2 (Gyan full build)** だけで調べました。製品の同梱 DLL と同じとは扱わないでください。

| 項目 | 観測値 |
| --- | --- |
| コーデック | MPEG-2 video / MPEG-TS |
| `avg_frame_rate` | `24/1` |
| `time_base` | `1/90000` |
| `start_time` | `1.441667` |
| `duration` | `3.000000` |
| `nb_frames` | 出力なし (総数不明) |
| `nb_read_frames` (全復号) | `48` |
| 映像の key packet 数 | `1` |
| FFmpeg 全復号 | エラー出力なし、終了コード 0 |
| mIV の概算式へ当てはめた総数 | `3 x 24 = 72` |

**確認できたのは、CLI での全復号と概算との差だけです。** 製品同梱 DLL での probe / plan、AI を含む mIV の実行、報告者との原因一致は未確認です。もし製品でもこの値になるなら、現在の分岐では key が 1 個なので時間ベースへ戻り、有限の 0〜72 を予定して実数 48 と食い違うと考えられます。`planned 72 frames, encoded 48 frames` はコードから予想したエラーで、製品で採取したログではありません。

### 生成・確認コマンド

新しい検証用ディレクトリで実行します。`-n` は既存ファイルを上書きしません。GPU・AI・実アプリは使いません。

```powershell
ffmpeg -hide_banner -loglevel error -n -f lavfi -i 'testsrc2=size=64x64:rate=24' -frames:v 48 -vf 'setpts=PTS+floor(N/24)/TB' -fps_mode vfr -c:v mpeg2video -g 500 -bf 2 -an valid-variable-timing-mpeg2.ts

ffprobe -v error -select_streams v:0 -count_frames -show_entries 'stream=codec_name,time_base,start_time,duration,nb_frames,nb_read_frames,avg_frame_rate' -of json valid-variable-timing-mpeg2.ts

ffprobe -v error -select_streams v:0 -show_packets -show_entries 'packet=flags' -of json valid-variable-timing-mpeg2.ts

ffmpeg -hide_banner -loglevel error -i valid-variable-timing-mpeg2.ts -map 0:v:0 -fps_mode passthrough -f null -
```

同じディレクトリの補助素材:

- `valid-short-mpeg2.mpg`: 通常の 24 FPS・48 frame の動画。CLI の `duration=1.958333`、総数未記載、実数 48 だったため、概算は 47 になります。製品での末尾欠落は未確認ですが、過少見積もりの回帰条件の参考になります。
- `valid-variable-timing-mpeg2.mpg`: 主素材と同じ時間操作の PS 版。生成時に muxer の `buffer underflow` が出たので、エラーなく作れた TS 版を主素材としました。この PS 版を「警告なしの正常入力」の根拠にはしないでください。

一次資料: FFmpeg の [AVStream](https://ffmpeg.org/doxygen/trunk/structAVStream.html) は、フレーム数が不明なら 0、状況によって duration が推定値になることを説明しています。mIV のコードから読み取った概算を、実数と同じ確度とは扱わないでください。

## 調査してほしいこと

1. まず製品同梱 FFmpeg で、主素材の probe・key の走査・計画・全復号の値を確認してください。mIV の既存関数を通し、可能なら AI を偽物に置き換えた非 UI のテストで不一致を確定してください。推定式を別の言語でなぞっただけの確認と区別します。
2. 総数の過大・過少推定、総数不明、key の少ない動画について、予定範囲と EOF の扱いを確かめてください。概算を確定値として扱わない直し方を検討します。
3. §1.798 の packet 順と表示順、seek 着地点の未照合、B frame / open GOP も照合してください。これらを今回の原因と決めつけず、別々の再現条件・修正範囲として整理します。
4. 同じエラーになる「前回 manifest と設定の食い違い」も確認し、既存の再試行・設定変更の扱いを整理してください。報告者がそれを行ったと推測で断定しません。
5. 修正方針、規模、必要な回帰テストを報告してください。**一致検査を外すだけ、フレームの欠落・重複を黙認して成功扱いにするだけの修正にはしないでください。** 完成済みの動画・途中までの作業・元動画を無断で消す、再開機能をなくす、UI を長時間止めるなどの変更もしません。

回帰の候補は、CFR / 間隔が変わる動画、B frame / open GOP、総数の既知・不明と概算の過大・過少、先頭の時刻が 0 でない入力、分割境界、再開、倍率・品質を変えた作業です。対象内で重複・欠落・末尾切り捨てがなく、既存の音声結合や時間の扱いを壊さないことを確認します。VFR 対応全体の作り直しまで今回の依頼で決定しているわけではありません。

実アプリ / GPU の確認が必要になった場合は、隔離環境と合成素材での内容・時間を先に示し、利用者の明示了承を得てください。過去に内蔵 GPU の AI 処理で操作不能の報告があるため、通常データ・通常設定での再現や、報告者への試行の繰り返しは依頼しません。

## 報告者とのやり取り

まず手元の合成素材とコードから調べます。必要になれば、既存の `mimageviewer.log` 内の `[VideoUpscale] task failed:` を含む 1 行で、フレーム数なのか設定の不一致なのかを分けられます。利用者へ頼む場合は全文送付や再処理ではなく、パス等を伏せたその 1 行に限定し、質問前にスレの追加投稿と既に回答済みの情報を確認してください。
