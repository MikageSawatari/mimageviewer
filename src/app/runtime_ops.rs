use super::*;

fn emit_visible_thumb_all_ready(state: &mut ScrollSettleState, latency_ms: f64) {
    state.all_ready_emitted = true;
    if crate::perf::is_enabled() {
        crate::perf::event(
            "ui",
            "visible_thumb_all_ready",
            None,
            0,
            &[
                ("settle_seq", serde_json::Value::from(state.seq)),
                ("latency_ms", serde_json::Value::from(latency_ms)),
                (
                    "target_count",
                    serde_json::Value::from(state.visible_target.len()),
                ),
            ],
        );
    }
}

#[cfg(test)]
mod container_icon_scroll_tests {
    use super::*;

    fn loaded_thumb(ctx: &egui::Context) -> crate::grid_item::ThumbnailState {
        crate::grid_item::ThumbnailState::loaded_raster(
            ctx.load_texture(
                "container-icon-scroll",
                egui::ColorImage::filled([1, 1], egui::Color32::WHITE),
                Default::default(),
            ),
            crate::thumb_loader::ThumbLoadOrigin::FinalCache,
            false,
            1,
            crate::source_coverage::SourceCoverage::FullSource,
            Some((1, 1)),
            None,
        )
    }

    fn setup_scroll(items: Vec<GridItem>) -> crate::app::AppTestEnvForTest {
        let mut app = crate::app::setup_app_for_test();
        app.visible_indices = (0..items.len()).collect();
        app.thumbnails = items
            .iter()
            .map(|_| crate::grid_item::ThumbnailState::Pending)
            .collect();
        app.items = items;
        app.settings.grid_cols = 8;
        app.last_cell_h = 100.0;
        app.last_viewport_h = 100.0;
        app
    }

    #[test]
    fn container_icon_scroll_partial_selection_still_waits_for_archive() {
        let mut app = setup_scroll(vec![
            GridItem::Folder("folder".into()),
            GridItem::ZipFile("book.zip".into()),
        ]);
        app.emit_scroll_settle_event();
        app.settings.thumb_container_icon_kinds = crate::grid_item::ContainerIconKinds {
            folder: true,
            ..crate::grid_item::ContainerIconKinds::NONE
        };
        app.check_visible_thumb_ready();
        let state = app.scroll_settle_state.as_ref().unwrap();
        assert_eq!(state.visible_target, HashSet::from([1]));
        assert!(!state.all_ready_emitted);
        app.thumbnails[1] = loaded_thumb(&egui::Context::default());
        app.check_visible_thumb_ready();
        assert!(app.scroll_settle_state.as_ref().unwrap().all_ready_emitted);
        app.emit_scroll_settle_event();
        assert_eq!(
            app.scroll_settle_state.as_ref().unwrap().visible_target,
            HashSet::from([1])
        );
        assert!(app.scroll_settle_state.as_ref().unwrap().all_ready_emitted);
    }

    #[test]
    fn container_icon_scroll_empty_and_already_loaded_targets_complete() {
        let mut app = setup_scroll(vec![GridItem::Folder("folder".into())]);
        app.settings.thumb_container_icon_kinds = crate::grid_item::ContainerIconKinds::ALL;
        app.emit_scroll_settle_event();
        let state = app.scroll_settle_state.as_ref().unwrap();
        assert_eq!(state.seq, app.scroll_settle_seq);
        assert!(state.visible_target.is_empty());
        assert!(state.all_ready_emitted);
        assert!(!state.first_ready_emitted);
        assert!(matches!(
            app.thumbnails[0],
            crate::grid_item::ThumbnailState::Pending
        ));

        app.settings.thumb_container_icon_kinds = crate::grid_item::ContainerIconKinds::NONE;
        app.thumbnails[0] = loaded_thumb(&egui::Context::default());
        app.emit_scroll_settle_event();
        let state = app.scroll_settle_state.as_ref().unwrap();
        assert_eq!(state.seq, app.scroll_settle_seq);
        assert_eq!(state.visible_target, HashSet::from([0]));
        assert!(state.all_ready_emitted);
        assert!(!state.first_ready_emitted);
    }

    #[test]
    fn container_icon_scroll_mixed_target_only_waits_for_images() {
        let mut app = setup_scroll(vec![
            GridItem::Folder("folder".into()),
            GridItem::Image("image.jpg".into()),
        ]);
        app.settings.thumb_container_icon_kinds = crate::grid_item::ContainerIconKinds::ALL;
        app.emit_scroll_settle_event();
        let state = app.scroll_settle_state.as_ref().unwrap();
        assert_eq!(state.visible_target, HashSet::from([1]));
        assert!(!state.all_ready_emitted);

        app.thumbnails[1] = loaded_thumb(&egui::Context::default());
        app.check_visible_thumb_ready();
        let state = app.scroll_settle_state.as_ref().unwrap();
        assert!(state.first_ready_emitted);
        assert!(state.all_ready_emitted);
        assert_eq!(state.newly_loaded, HashSet::from([1]));
    }

    #[test]
    fn container_icon_scroll_toggle_completes_without_new_pixels() {
        let mut app = setup_scroll(vec![GridItem::Folder("folder".into())]);
        app.emit_scroll_settle_event();
        let seq = app.scroll_settle_seq;
        assert!(!app.scroll_settle_state.as_ref().unwrap().all_ready_emitted);

        app.settings.thumb_container_icon_kinds = crate::grid_item::ContainerIconKinds::ALL;
        app.check_visible_thumb_ready();
        let state = app.scroll_settle_state.as_ref().unwrap();
        assert_eq!(state.seq, seq);
        assert!(state.visible_target.is_empty());
        assert!(state.all_ready_emitted);
        assert!(!state.first_ready_emitted);
    }

    #[test]
    fn container_icon_scroll_toggle_prunes_both_covered_sets() {
        let mut app = setup_scroll(vec![
            GridItem::Folder("loaded-before".into()),
            GridItem::Folder("loaded-after".into()),
            GridItem::Image("image.jpg".into()),
        ]);
        let ctx = egui::Context::default();
        app.thumbnails[0] = loaded_thumb(&ctx);
        app.emit_scroll_settle_event();
        app.thumbnails[1] = loaded_thumb(&ctx);
        app.check_visible_thumb_ready();
        let state = app.scroll_settle_state.as_ref().unwrap();
        assert_eq!(state.loaded_at_settle, HashSet::from([0]));
        assert_eq!(state.newly_loaded, HashSet::from([1]));
        assert!(!state.all_ready_emitted);

        app.settings.thumb_container_icon_kinds = crate::grid_item::ContainerIconKinds::ALL;
        app.check_visible_thumb_ready();
        let state = app.scroll_settle_state.as_ref().unwrap();
        assert_eq!(state.visible_target, HashSet::from([2]));
        assert!(state.loaded_at_settle.is_empty());
        assert!(state.newly_loaded.is_empty());
        assert!(!state.all_ready_emitted);

        app.thumbnails[2] = loaded_thumb(&ctx);
        app.check_visible_thumb_ready();
        assert!(app.scroll_settle_state.as_ref().unwrap().all_ready_emitted);
    }
}

// scroll_settle 計装の helper 群は inherent impl (trait method ではない)
impl App {
    /// `App::update` 冒頭で 1 回呼ぶ。同フレーム内の wheel / arrow keys / Page / Home / End と
    /// 一覧 (サムネイル・詳細表示) 上で解釈され得る Touch Move / End を ctx.input から拾い、prefetch 用
    /// timestamp を即時更新する。End も対象にすることで、指を止めてから離した frame に
    /// snap glide が始まる前の gate が一瞬開くことを防ぐ。
    ///
    /// なぜ早期検出か: `update_keep_range_and_requests` の gate 判定 (line 18204 付近) は
    /// 同フレーム内の `process_scroll` / `handle_keyboard` の `scroll_offset_y` mutate より前に
    /// 走るので、offset 変化ベースの検出 (= `update_scroll_settle_state`) では 1 フレ遅れる。
    /// → input intent ベースなら gate 判定時に既に立っている。
    ///
    /// scrollbar drag は `update_scroll_settle_state` の offset 変化 fallback で 1 フレ遅れて拾う。
    /// grid touch はこの early intent で同フレームの prefetch を止め、端数だけ動くフレームでも
    /// settle / idle を止めるため認識器の command 適用境界から
    /// `note_grid_touch_scroll_activity` を明示的に呼ぶ。
    pub(super) fn detect_scroll_input_intent(&mut self, ctx: &egui::Context) {
        let grid_touch_scroll_intent = !crate::touch_correlation::touch_gestures_disabled()
            && !self.viewer_session_blocks_main_window()
            && !self.any_dialog_open()
            && ctx.input(|input| {
                input.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Touch {
                            phase: egui::TouchPhase::Move | egui::TouchPhase::End,
                            ..
                        }
                    )
                })
            });
        let options = ctx.options(|options| options.input_options);
        let scrolling = grid_touch_scroll_intent
            || ctx.input(|i| {
                crate::wheel_input::remaining_wheel_inputs(i, options)
                    .iter()
                    .any(|wheel| wheel.delta.length() > 0.1)
                    || i.key_pressed(egui::Key::ArrowDown)
                    || i.key_pressed(egui::Key::ArrowUp)
                    || i.key_pressed(egui::Key::PageDown)
                    || i.key_pressed(egui::Key::PageUp)
                    || i.key_pressed(egui::Key::Home)
                    || i.key_pressed(egui::Key::End)
            });
        if scrolling {
            self.last_prefetch_scroll_at = Some(std::time::Instant::now());
        }
    }

    /// Records a fullscreen seek-bar drag as scroll-like intent.
    ///
    /// Dragging the seek bar sweeps the keep range across the book exactly the way
    /// scrolling sweeps it across the grid, but it arrives as a pointer drag, so none of
    /// the conditions above see it and thumbnail prefetch is never held back. Measured on
    /// 2026-09-04: during a drag, 1,410 of 1,968 thumbnail enqueues in twelve seconds were
    /// prefetch, and every fullscreen frame over 100ms had that work in flight. Paging with
    /// the keyboard did not have the problem because arrow and page keys are already
    /// counted here - which is why the report was specific to the seek bar.
    ///
    /// Only the prefetch gate's clock is touched. The grid's own scroll bookkeeping
    /// (offset tracking, settle state) belongs to the grid and is not ours to reset.
    pub(crate) fn note_fullscreen_seek_activity(&mut self) {
        self.last_prefetch_scroll_at = Some(std::time::Instant::now());
    }

    /// Records grid touch-scroll activity even when only the fractional
    /// drawing remainder moved and the canonical row anchor stayed unchanged.
    /// Keeping all scroll/idle clocks on this explicit boundary prevents
    /// prefetch and idle upgrades from restarting while a finger is down.
    pub(crate) fn note_grid_touch_scroll_activity(&mut self) {
        let now = std::time::Instant::now();
        self.last_prefetch_scroll_at = Some(now);
        self.last_scroll_event_at = Some(now);
        self.last_scroll_change_time = now;
        self.last_scroll_offset_y_tracked = self.grid_scroll.offset();
        self.last_input_at = Some(now);
        self.scroll_settle_state = None;
    }

    /// `update_scroll_settle_state`: scroll_offset_y の変化検出 + 300ms 経過後の
    /// settle イベント発火 + first/all ready 計測の更新。
    /// `App::update` の終盤 (= render_grid 反映後) で呼ぶ。
    pub(super) fn update_scroll_settle_state(&mut self) {
        let now = std::time::Instant::now();
        let cur_offset = self.grid_scroll.offset();
        if (cur_offset - self.prev_scroll_offset_y).abs() > 0.5 {
            self.last_scroll_event_at = Some(now);
            // prefetch gate にも fallback で書く (= scrollbar drag 等の保険)。
            // settle で clear されないので backstop の計時起点に使える。
            self.last_prefetch_scroll_at = Some(now);
            self.prev_scroll_offset_y = cur_offset;
            // 新しいスクロールが始まったので前 settle 状態を破棄
            self.scroll_settle_state = None;
        }

        // settle 判定: 最後の scroll から 300ms 経過 + scroll_settle_state 未発火
        const SETTLE_THRESHOLD: std::time::Duration = std::time::Duration::from_millis(300);
        let should_emit_settle = self
            .last_scroll_event_at
            .is_some_and(|t| now.saturating_duration_since(t) >= SETTLE_THRESHOLD)
            && self.scroll_settle_state.is_none();

        if should_emit_settle {
            self.emit_scroll_settle_event();
        }

        // settle 後の first/all ready チェック (poll_thumbnails で更新済みの thumbnails 状態を見る)
        self.check_visible_thumb_ready();
    }

    /// scroll_settle イベントを 1 回 emit + scroll_settle_state を初期化。
    fn emit_scroll_settle_event(&mut self) {
        // 現フレームの visible 範囲を計算 (render_grid 反映後なのでこの値で正)
        let cell_h = self.last_cell_h.max(32.0);
        let viewport_h = self.last_viewport_h.max(cell_h);
        let cols = self.settings.grid_cols.max(1);
        let rows_per_page = (viewport_h / cell_h).ceil() as usize;
        let items_per_page = (rows_per_page * cols).max(1);
        let vis_count = self.visible_indices.len();
        if vis_count == 0 {
            return;
        }
        let vis_first_raw = (self.grid_scroll.offset() / cell_h) as usize * cols;
        let vis_first = vis_first_raw.min(vis_count.saturating_sub(1));
        let vis_end = vis_first.saturating_add(items_per_page).min(vis_count);

        // 厳密 visible の raw idx 集合 + 既 Loaded 集合 (= 二重カウント防止、Codex P2-3)
        let visible_target: HashSet<usize> = self.visible_indices[vis_first..vis_end]
            .iter()
            .copied()
            .filter(|&idx| {
                !self.items.get(idx).is_some_and(|item| {
                    crate::grid_item::container_icon_only(
                        item,
                        self.settings.thumb_container_icon_kinds,
                    )
                })
            })
            .collect();
        let loaded_at_settle: HashSet<usize> = visible_target
            .iter()
            .copied()
            .filter(|i| {
                matches!(
                    self.thumbnails.get(*i),
                    Some(crate::grid_item::ThumbnailState::Loaded { .. })
                )
            })
            .collect();
        let already_loaded = loaded_at_settle.len();

        self.scroll_settle_seq = self.scroll_settle_seq.wrapping_add(1);
        let seq = self.scroll_settle_seq;
        let settled_at = std::time::Instant::now();
        let target_count = visible_target.len();

        if crate::perf::is_enabled() {
            // **注 (Codex follow-up)**: perf::event の seq 引数 (= 4 番目) は input
            // correlation 用で `seq` field に書かれる。scroll_settle 自体は入力イベント
            // ではないので `0` で送る。settle 識別は `settle_seq` field を使う
            // (first_ready / all_ready 側の `settle_seq` と join 可能)。
            let mut fields: Vec<(&str, serde_json::Value)> = vec![
                ("settle_seq", serde_json::Value::from(seq)),
                (
                    "visible_target_count",
                    serde_json::Value::from(target_count),
                ),
                ("visible_first_idx", serde_json::Value::from(vis_first)),
                ("already_loaded", serde_json::Value::from(already_loaded)),
                (
                    "vis_first_raw_idx",
                    serde_json::Value::from(
                        self.visible_indices.get(vis_first).copied().unwrap_or(0),
                    ),
                ),
            ];
            if let Some(snap) = crate::pdf_loader::pool_queue_snapshot() {
                fields.push(("pool_critical", serde_json::Value::from(snap.critical)));
                fields.push((
                    "pool_high_normal",
                    serde_json::Value::from(snap.high_normal),
                ));
                fields.push(("pool_normal", serde_json::Value::from(snap.normal)));
                fields.push(("pool_in_flight", serde_json::Value::from(snap.in_flight)));
            }
            crate::perf::event("ui", "scroll_settle", None, 0, &fields);
        }

        let mut state = ScrollSettleState {
            seq,
            settled_at,
            visible_target,
            loaded_at_settle,
            newly_loaded: HashSet::new(),
            first_ready_emitted: false,
            all_ready_emitted: false,
        };
        // 空 target と全画像が既読込の settle も、analyzer が要求する同じ seq の
        // completion endpoint を出す。新しく届いた画像は無いので first_ready は出さない。
        if already_loaded >= target_count {
            emit_visible_thumb_all_ready(&mut state, 0.0);
        }
        self.scroll_settle_state = Some(state);
        // 次の scroll を待つ (settle 済みなので last_scroll_event_at は clear)
        self.last_scroll_event_at = None;
    }

    /// settle window 内で visible 範囲の thumbnail が Loaded 化したか確認、
    /// first_ready / all_ready を emit。
    fn check_visible_thumb_ready(&mut self) {
        let Some(state) = self.scroll_settle_state.as_mut() else {
            return;
        };
        if state.all_ready_emitted {
            return;
        }

        // settle 開始後に設定が ON になっても、表示しない代表画像を待たない。
        // covered の集合も target と同じ範囲に絞り、除外済みの Loaded が残った画像を
        // 覆ったものとして数えられないようにする。
        state.visible_target.retain(|&idx| {
            !self.items.get(idx).is_some_and(|item| {
                crate::grid_item::container_icon_only(
                    item,
                    self.settings.thumb_container_icon_kinds,
                )
            })
        });
        state
            .loaded_at_settle
            .retain(|idx| state.visible_target.contains(idx));
        state
            .newly_loaded
            .retain(|idx| state.visible_target.contains(idx));

        // 新規 Loaded 化を集める。
        // **Codex P2-3 対応**: settle 時点で既に Loaded だった idx (= loaded_at_settle に
        // 入ってる) は newly_loaded に含めない。さもないと all_ready の二重カウントで
        // 早期発火 (未ロードが残ってるのに all_ready) する。
        let mut newly: Vec<usize> = Vec::new();
        for &idx in state.visible_target.iter() {
            if state.loaded_at_settle.contains(&idx) {
                continue; // settle 時点で既に Loaded → 二重カウント防止
            }
            if state.newly_loaded.contains(&idx) {
                continue;
            }
            if matches!(
                self.thumbnails.get(idx),
                Some(crate::grid_item::ThumbnailState::Loaded { .. })
            ) {
                newly.push(idx);
            }
        }
        for idx in &newly {
            state.newly_loaded.insert(*idx);
        }
        // first_ready
        if !newly.is_empty() && !state.first_ready_emitted {
            state.first_ready_emitted = true;
            if crate::perf::is_enabled() {
                let latency_ms = state.settled_at.elapsed().as_secs_f64() * 1000.0;
                crate::perf::event(
                    "ui",
                    "visible_thumb_first_ready",
                    None,
                    0, // input correlation 不要、settle_seq で join
                    &[
                        ("settle_seq", serde_json::Value::from(state.seq)),
                        ("latency_ms", serde_json::Value::from(latency_ms)),
                        ("idx", serde_json::Value::from(*newly.first().unwrap_or(&0))),
                        (
                            "already_loaded_at_settle",
                            serde_json::Value::from(state.loaded_at_settle.len()),
                        ),
                        (
                            "target_count",
                            serde_json::Value::from(state.visible_target.len()),
                        ),
                    ],
                );
            }
        }
        // all_ready: loaded_at_settle ∪ newly_loaded が target を覆ったか
        let total_covered = state.loaded_at_settle.len() + state.newly_loaded.len();
        if total_covered >= state.visible_target.len() && !state.all_ready_emitted {
            let latency_ms = state.settled_at.elapsed().as_secs_f64() * 1000.0;
            emit_visible_thumb_all_ready(state, latency_ms);
        }
    }

    /// `pdf_loader::pool_queue_snapshot` を 1 秒 tick で emit (frame-driven、pool 未初期化なら skip)。
    pub(super) fn maybe_emit_pool_queue_snapshot(&mut self) {
        if !crate::perf::is_enabled() {
            return;
        }
        let now = std::time::Instant::now();
        let elapsed = self
            .last_pdf_pool_snapshot_at
            .map(|t| now.saturating_duration_since(t))
            .unwrap_or(std::time::Duration::MAX);
        if elapsed < std::time::Duration::from_secs(1) {
            return;
        }
        let Some(snap) = crate::pdf_loader::pool_queue_snapshot() else {
            // pool 未初期化 → emit せず last_at も更新しない (次フレームで再チェック)
            return;
        };
        self.last_pdf_pool_snapshot_at = Some(now);
        crate::perf::event(
            "pdf",
            "pool_queue_snapshot",
            None,
            0,
            &[
                ("critical", serde_json::Value::from(snap.critical)),
                ("high_normal", serde_json::Value::from(snap.high_normal)),
                ("normal", serde_json::Value::from(snap.normal)),
                ("in_flight", serde_json::Value::from(snap.in_flight)),
                (
                    "in_flight_age_max_ms",
                    serde_json::Value::from(snap.in_flight_age_ms_max),
                ),
                (
                    "in_flight_age_p95_ms",
                    serde_json::Value::from(snap.in_flight_age_ms_p95),
                ),
                (
                    "in_flight_age_p50_ms",
                    serde_json::Value::from(snap.in_flight_age_ms_p50),
                ),
            ],
        );
        if let Some(deferred) = crate::pdf_loader::take_pool_open_deferred_stats()
            && !deferred.is_empty()
        {
            crate::perf::event(
                "pdf",
                "pool_open_deferred",
                None,
                0,
                &[
                    (
                        "critical_cap",
                        serde_json::Value::from(deferred.critical_cap),
                    ),
                    (
                        "high_normal_cap",
                        serde_json::Value::from(deferred.high_normal_cap),
                    ),
                    (
                        "high_normal_higher_priority_pending",
                        serde_json::Value::from(deferred.high_normal_higher_priority_pending),
                    ),
                    ("normal_cap", serde_json::Value::from(deferred.normal_cap)),
                    (
                        "normal_higher_priority_pending",
                        serde_json::Value::from(deferred.normal_higher_priority_pending),
                    ),
                ],
            );
        }
    }

    /// 旧 `eframe::App::on_exit` の中身。trait impl は 1 つしか書けないので、
    /// scroll_settle helper 群を inherent impl に逃がす都合上、本体を inherent
    /// メソッドに移して trait impl 側から委譲する。
    pub(super) fn on_exit_inner(&mut self) {
        self.on_exit_inner_with_dsp_wait(
            #[cfg(windows)]
            |app, deadline| app.dsp_processing.wait_for_exit_quiescence(deadline),
        );
    }

    pub(super) fn on_exit_inner_with_dsp_wait(
        &mut self,
        #[cfg(windows)] wait_for_dsp: impl FnOnce(&Self, std::time::Instant) -> bool,
    ) {
        self.range_fill.take();
        self.finish_preparation(
            crate::app::playback_preparation::PreparationFinishReason::DiscardPlayer,
        );
        self.sana_colorize.shutdown();
        self.finish_ring_picker_before_persistence();
        // Normal root-close admission already waited through registration and
        // persistence. Fence a bypassed close before any exit-time Settings save.
        self.browser_integration.finish_for_exit(&mut self.settings);
        self.close_agent_permission_saver_for_exit();
        self.cut_clipboard.shutdown();
        // 最後の UI 差分と debounce 中の書き込みを、settings の終了保存より先に確定する。
        self.flush_favorite_view_writes_for_exit();
        // 一括編集が中央DBへcommit済みなら、成功 outcome をsidecarへ反映してから
        // 後段の終了時flushへ渡す。未着手の次itemはcancelで開始しない。
        self.finish_bulk_page_edit_for_exit();
        // 明示メタ情報転送を先にキャンセルして worker を join する。import は現在項目の
        // transaction 境界まで、export は原子的 publish 前までで止まり、その後の終了時
        // DB flush と競合しない。
        drop(self.metadata_transfer.take());
        // 仮想ページの展開要求を止めて worker を回収した後、process 単位 temp を掃除する。
        // 先に temp を消すと、終了と競合した worker が同じパスへ書き戻して孤児を残す。
        self.shutdown_external_tool_materializer();
        // Stop new DSP work at the existing boundary, before capturing resume positions.
        // Sound's cached window rectangle belongs in the first settings save.
        #[cfg(windows)]
        let dsp_deadline = {
            self.sync_native_video_main_cloak(false);
            self.save_effetune_gui_rect();
            self.cancel_remote_video_stream_state(
                mimageviewer_ipc::VideoStreamErrorCode::Failed,
                "アプリを終了しています",
            );
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            self.dsp_processing.begin_exit_quiescence();
            deadline
        };
        self.stop_video_upscale_queue_for_exit();
        self.cancel_smart_folder_pending();
        // 再生中の動画 / 音声の現在位置を resume map に確定してから保存する
        // (角度⑤ Sol P2: `close_fullscreen` を経ない終了では最後の再生位置が
        // settings 保存に乗らず、前回 capture 時点の値へ巻き戻っていた)。
        self.save_all_video_resume_positions();
        #[cfg(windows)]
        self.save_detached_video_resume_positions_for_exit();
        self.persist_window_state_and_flush(crate::app::PersistScope::ProcessIsStopping);
        // Metadata cancellation has harvested its committed batch and the last normal
        // resume has been enqueued. Only the outer process owner joins the shift FIFO.
        self.transfer_spread_shift_exit_ownership();
        // Normal frames only enqueue latest-value journal snapshots. Exit is the one boundary
        // that waits for the writer so the next startup can recover every unfinished rename.
        if let Err(error) = self.flush_rename_migration_journal() {
            crate::logger::log(format!(
                "[RENAME-MIG] exit journal flush remained unsaved: {error}"
            ));
        }
        // Preserve settings and pending edits even if the plugin host is slow.
        // Bridge teardown still belongs to Drop; only wait and snapshot here.
        #[cfg(windows)]
        {
            if wait_for_dsp(self, dsp_deadline) {
                let effetune_exit = self.effetune.begin_exit_capture();
                // T22: state snapshot has its own bounded host deadline.
                let states =
                    self.snapshot_vst3_states_into_settings(std::time::Duration::from_secs(2));
                let positions = self.snapshot_vst3_window_positions_into_settings();
                if states > 0 || positions > 0 {
                    self.settings.save();
                }
                self.effetune.finish_for_exit(effetune_exit);
            } else {
                crate::logger::log(
                    "DSP exit quiescence timed out; retaining previously saved plugin states",
                );
            }
        }
    }
}

#[cfg(all(test, windows))]
mod session_end_tests {
    use super::*;
    use crate::settings::{Settings, SmartFolderDefinition, SmartFolderRule, Vst3PluginEntry};
    use crate::video::dsp::bridge::{Bridge, Event};
    use crate::video::dsp::coordinator::DspOwner;
    use std::sync::atomic::AtomicBool;
    use std::time::Instant;

    #[test]
    fn session_end_1448_settings_and_edits_saved_before_wait_and_preserved_after_vst_capture() {
        let mut env = crate::app::setup_app_for_test();
        let folder = env.tmp.path().to_path_buf();
        let path = folder.join("clip.mp4");
        let key = crate::adjustment_db::normalize_path(&path);
        env.current_folder = Some(folder.clone());
        env.items_are_drive_list = false;
        env.settings.last_folder = Some(folder.clone());
        env.items = vec![GridItem::Video(path.clone())];
        env.selected = Some(0);
        env.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(crate::video::VideoPlayer::disconnected_for_test(path, 40.0)),
                load_seq: 0,
            },
        );
        let mut definition = SmartFolderDefinition::new("old name");
        definition
            .rules
            .push(SmartFolderRule::new(folder, false, Default::default()));
        env.settings.smart_folders = vec![definition.clone()];
        definition.name = "edited name".into();
        env.smart_folder_editor_draft = Some(definition);
        env.settings.vst3_enabled = true;
        env.settings.vst3_plugins = vec![Vst3PluginEntry {
            path: "fake-host".into(),
            bypass: false,
            state: Some("QQ==".into()),
            user_hidden: false,
            gui_pos: None,
            gui_size: None,
        }];
        let (host, commands, events) = Bridge::fake_host_for_test();
        env.dsp_bridge.install_fake_host_for_test(host);
        env.dsp_bridge.mark_enabled_without_bridge_for_test();

        let owner = DspOwner::Local {
            pump_instance: 1,
            epoch: 1,
        };
        let request = env.dsp_processing.reserve(owner).unwrap();
        assert!(
            env.dsp_processing
                .wait_handoff(request, Instant::now(), &AtomicBool::new(false))
                .unwrap()
                .grant()
        );
        let permit = env.dsp_processing.permit(request).unwrap();
        let assert_saved = |saved: &Settings| {
            assert_eq!(saved.last_cursor_name.as_deref(), Some("clip.mp4"));
            assert_eq!(
                saved
                    .video_resume_positions
                    .get(&key)
                    .map(crate::settings::VideoResumePosition::stored_secs),
                Some(&40.0)
            );
            assert_eq!(saved.smart_folders[0].name, "edited name");
        };

        env.on_exit_inner_with_dsp_wait(|app, _deadline| {
            // The first save must have landed while the original block is still in flight.
            assert!(!app.dsp_processing.wait_for_exit_quiescence(Instant::now()));
            assert!(app.dsp_processing.reserve(owner).is_none());
            assert!(app.dsp_processing.permit(request).is_none());
            let saved = Settings::load();
            assert_saved(&saved);
            assert_eq!(saved.vst3_plugins[0].state.as_deref(), Some("QQ=="));
            assert!(
                commands.try_recv().is_err(),
                "VST query preceded persistence"
            );
            events.emit(Event::PluginState {
                state: "Qg==".into(),
                slot_id: 0,
                request_id: None,
                error: None,
            });
            drop(permit);
            app.dsp_processing.wait_for_exit_quiescence(Instant::now())
        });
        assert_eq!(commands.try_recv().unwrap()["cmd"], "query_state");
        let saved = Settings::load();
        assert_saved(&saved);
        assert_eq!(saved.vst3_plugins[0].state.as_deref(), Some("Qg=="));
    }

    #[test]
    fn session_end_1448_dsp_admission_stops_before_resume_capture() {
        // The disconnected resume fixture cannot observe DSP admission during
        // position capture. Check the production order at that call boundary.
        let body = include_str!("runtime_ops.rs")
            .split_once("fn on_exit_inner_with_dsp_wait(")
            .unwrap()
            .1
            .split_once("mod session_end_tests")
            .unwrap()
            .0;
        let stop = body
            .find("self.dsp_processing.begin_exit_quiescence()")
            .unwrap();
        let resume = body.find("self.save_all_video_resume_positions()").unwrap();
        let persist = body.find("self.persist_window_state_and_flush(").unwrap();
        let journal = body.find("self.flush_rename_migration_journal()").unwrap();
        let wait = body.find("wait_for_dsp(self, dsp_deadline)").unwrap();
        assert!(stop < resume && resume < persist && persist < journal && journal < wait);
        assert!(body[..stop].contains("std::time::Duration::from_secs(2)"));
    }
}
