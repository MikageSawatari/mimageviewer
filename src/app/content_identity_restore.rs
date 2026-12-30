use std::sync::mpsc;
use std::time::Duration;

use super::{App, book_structural_op::key_matches_scope};

const POLL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Clone, Debug)]
pub(crate) struct ContentRestorePrompt {
    candidates: Vec<crate::content_identity::RestoreCandidate>,
    pub(crate) ui_rows: Vec<crate::ui_dialogs::content_restore::ContentRestoreUiRow>,
    pub(crate) dont_ask_again: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContentRestorePromptAction {
    Restore,
    Close,
}

#[derive(Debug)]
enum ContentRestorePromptDecision {
    Restore {
        selected: Vec<crate::content_identity::SelectedRestore>,
        declined: Vec<crate::content_identity::DeclinedRestore>,
        disable_future_prompts: bool,
    },
    Close {
        disable_future_prompts: bool,
    },
}

fn apply_disable_choice_to_settings(
    settings: &mut crate::settings::Settings,
    disable: bool,
) -> bool {
    if !disable || !settings.edit_restore_prompt_enabled {
        return false;
    }
    settings.edit_restore_prompt_enabled = false;
    true
}

fn merge_content_restore_sidecars(
    sidecars: &mut std::collections::HashMap<std::path::PathBuf, crate::sidecar::SidecarFile>,
    mirrors: Vec<crate::content_identity::RestoreSidecarMirror>,
    sidecar_bases: Vec<crate::sidecar::SidecarFile>,
) {
    let mut sidecar_bases = sidecar_bases
        .into_iter()
        .map(|sidecar| (sidecar.folder().to_path_buf(), sidecar))
        .collect::<std::collections::HashMap<_, _>>();
    for mirror in mirrors {
        if !sidecars.contains_key(&mirror.folder)
            && let Some(sidecar) = sidecar_bases.remove(&mirror.folder)
        {
            sidecars.insert(mirror.folder.clone(), sidecar);
        }
        if let Some(sidecar) = sidecars.get_mut(&mirror.folder) {
            sidecar.replace_edit_bundle(&mirror.rel_key, mirror.entry);
        }
    }
}

pub(crate) struct ContentIdentityRestorePending {
    rx: mpsc::Receiver<crate::content_identity::ContentRestoreReport>,
}

impl ContentRestorePrompt {
    /// UI-only candidates: restoration is never submitted by stability tests.
    #[cfg(test)]
    pub(crate) fn dialog_stability_fixture(
        ui_rows: Vec<crate::ui_dialogs::content_restore::ContentRestoreUiRow>,
    ) -> Self {
        Self {
            candidates: Vec::new(),
            ui_rows,
            dont_ask_again: false,
        }
    }

    pub(crate) fn from_candidates(
        candidates: Vec<crate::content_identity::RestoreCandidate>,
    ) -> Option<Self> {
        let mut retained = Vec::new();
        let mut ui_rows = Vec::new();
        for mut candidate in candidates {
            if candidate.sources.is_empty() {
                continue;
            }
            crate::content_identity::sort_restore_sources(&mut candidate.sources);
            let file_name = candidate
                .target_path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| candidate.target_path.display().to_string());
            let display_paths: Vec<_> = candidate
                .sources
                .iter()
                .map(|source| {
                    (!source.source_exists)
                        .then(|| {
                            crate::rename_key_migration::stale_destination_original_path(
                                &source.path,
                            )
                        })
                        .flatten()
                        .unwrap_or_else(|| source.path.clone())
                })
                .collect();
            let mut display_counts = std::collections::HashMap::new();
            let mut original_counts = std::collections::HashMap::new();
            for (source, display) in candidate.sources.iter().zip(&display_paths) {
                *display_counts
                    .entry(crate::path_key::normalize_keep_drive(display))
                    .or_insert(0usize) += 1;
                *original_counts
                    .entry(crate::path_key::normalize_keep_drive(&source.path))
                    .or_insert(0usize) += 1;
            }
            let sources = candidate
                .sources
                .iter()
                .zip(&display_paths)
                .map(|(source, display)| {
                    let key = crate::path_key::normalize_keep_drive(display);
                    let changed = display != &source.path;
                    let collision =
                        display_counts[&key] > 1 || (changed && original_counts.contains_key(&key));
                    let path = if collision { &source.path } else { display };
                    crate::ui_dialogs::content_restore::ContentRestoreUiSource {
                        path: path.display().to_string(),
                        source_exists: source.source_exists,
                    }
                })
                .collect();
            ui_rows.push(crate::ui_dialogs::content_restore::ContentRestoreUiRow {
                file_name,
                selected: true,
                source_index: 0,
                sources,
            });
            retained.push(candidate);
        }
        (!retained.is_empty()).then_some(Self {
            candidates: retained,
            ui_rows,
            dont_ask_again: false,
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.candidates.len()
    }

    fn decide(self, action: ContentRestorePromptAction) -> ContentRestorePromptDecision {
        if action == ContentRestorePromptAction::Close {
            return ContentRestorePromptDecision::Close {
                disable_future_prompts: self.dont_ask_again,
            };
        }
        let mut selected = Vec::new();
        let mut declined = Vec::new();
        for (candidate, row) in self.candidates.into_iter().zip(self.ui_rows) {
            if row.selected {
                if let Some(source) = candidate.sources.get(row.source_index).cloned() {
                    selected.push(crate::content_identity::SelectedRestore { candidate, source });
                }
            } else {
                declined.push(crate::content_identity::DeclinedRestore {
                    full_hash: candidate.full_hash,
                    target_key: candidate.target_key,
                });
            }
        }
        ContentRestorePromptDecision::Restore {
            selected,
            declined,
            disable_future_prompts: self.dont_ask_again,
        }
    }
}

impl ContentIdentityRestorePending {
    fn spawn(
        selected: Vec<crate::content_identity::SelectedRestore>,
        declined: Vec<crate::content_identity::DeclinedRestore>,
        input_seq: u64,
        load_sidecar_bases: bool,
    ) -> Result<Self, String> {
        let data_dir = crate::data_dir::get();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("content-identity-restore".into())
            .spawn(move || {
                let started = std::time::Instant::now();
                crate::logger::log(format!(
                    "content_identity: restore started restores={} declines={}",
                    selected.len(),
                    declined.len()
                ));
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "content_identity",
                        "restore_begin",
                        None,
                        input_seq,
                        &[
                            ("restores", serde_json::Value::from(selected.len())),
                            ("declines", serde_json::Value::from(declined.len())),
                        ],
                    );
                }
                let mut last_stage = "";
                let mut last_reported = 0usize;
                let report = crate::content_identity::restore_candidates_at_with_progress(
                    &data_dir,
                    &selected,
                    &declined,
                    load_sidecar_bases,
                    |stage, processed, total| {
                        if processed == 0 {
                            return;
                        }
                        if stage != last_stage {
                            last_reported = 0;
                        }
                        if processed != last_reported
                            && (stage != last_stage
                                || processed == total
                                || processed >= last_reported.saturating_add(1_000))
                        {
                            let ms = started.elapsed().as_secs_f64() * 1000.0;
                            crate::logger::log(format!(
                                "content_identity: restore progress stage={stage} processed={processed} total={total} elapsed_ms={ms:.0}"
                            ));
                            if crate::perf::is_enabled() {
                                crate::perf::event(
                                    "content_identity",
                                    "restore_progress",
                                    None,
                                    input_seq,
                                    &[
                                        ("stage", serde_json::Value::from(stage)),
                                        ("processed", serde_json::Value::from(processed)),
                                        ("total", serde_json::Value::from(total)),
                                        ("ms", serde_json::Value::from(ms)),
                                    ],
                                );
                            }
                            last_stage = stage;
                            last_reported = processed;
                        }
                    },
                );
                crate::logger::log(format!(
                    "content_identity: restore worker completed restores={} declines={} errors={} elapsed_ms={:.0}",
                    report.requested_restores,
                    report.requested_declines,
                    report.errors.len(),
                    started.elapsed().as_secs_f64() * 1000.0,
                ));
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "content_identity",
                        "restore_end",
                        None,
                        input_seq,
                        &[
                            (
                                "ms",
                                serde_json::Value::from(started.elapsed().as_secs_f64() * 1000.0),
                            ),
                            (
                                "restores",
                                serde_json::Value::from(report.requested_restores),
                            ),
                            (
                                "declines",
                                serde_json::Value::from(report.requested_declines),
                            ),
                            ("errors", serde_json::Value::from(report.errors.len())),
                            (
                                "database_opens",
                                serde_json::Value::from(report.database_opens),
                            ),
                        ],
                    );
                }
                let _ = tx.send(report);
            })
            .map_err(|error| error.to_string())?;
        Ok(Self { rx })
    }

    fn try_recv(
        &self,
    ) -> Result<crate::content_identity::ContentRestoreReport, mpsc::TryRecvError> {
        self.rx.try_recv()
    }
}

impl App {
    pub(crate) fn set_content_restore_candidates(
        &mut self,
        candidates: Vec<crate::content_identity::RestoreCandidate>,
    ) {
        self.content_restore_prompt = ContentRestorePrompt::from_candidates(candidates);
    }

    pub(crate) fn clear_content_restore_prompt(&mut self) {
        self.content_restore_prompt = None;
    }

    /// 背面入力を止める述語と描画側が共有する唯一の可視性判定。
    /// 先行 batch の完了待ち中に次フォルダの候補が届いた場合も、候補を保持して順番に出す。
    pub(crate) fn content_restore_window_visible(&self) -> bool {
        self.book_structural_op.is_none()
            && self.fullscreen_idx.is_none()
            && self.content_identity_restore_pending.is_none()
            && self.content_restore_prompt.is_some()
    }

    pub(crate) fn handle_content_restore_prompt_action(
        &mut self,
        ctx: &egui::Context,
        action: ContentRestorePromptAction,
    ) {
        // Detection may finish after structural admission. Keep its prompt and
        // choices until the operation finishes; only new input is blocked here.
        if self.book_structural_op.is_some() {
            return;
        }
        if self.content_restore_prompt.as_ref().is_some_and(|prompt| {
            action == ContentRestorePromptAction::Restore
                || (prompt.dont_ask_again && self.settings.edit_restore_prompt_enabled)
        }) && self.book_append_undo_in_progress()
        {
            self.admit_book_append_followup_mutation();
            return;
        }
        let Some(prompt) = self.content_restore_prompt.take() else {
            return;
        };
        match prompt.decide(action) {
            ContentRestorePromptDecision::Close {
                disable_future_prompts,
            } => self.apply_content_restore_disable_choice(disable_future_prompts),
            ContentRestorePromptDecision::Restore {
                selected,
                declined,
                disable_future_prompts,
            } => {
                self.apply_content_restore_disable_choice(disable_future_prompts);
                self.start_content_identity_restore(ctx, selected, declined);
            }
        }
    }

    fn apply_content_restore_disable_choice(&mut self, disable: bool) {
        if self.apply_content_restore_disable_choice_to_runtime(disable) {
            self.settings.save();
        }
    }

    fn apply_content_restore_disable_choice_to_runtime(&mut self, disable: bool) -> bool {
        if disable
            && self.settings.edit_restore_prompt_enabled
            && !self.admit_book_append_followup_mutation()
        {
            return false;
        }
        let old_enabled = self.settings.edit_restore_prompt_enabled;
        if !apply_disable_choice_to_settings(&mut self.settings, disable) {
            return false;
        }
        self.sync_content_identity_detection_setting(old_enabled);
        true
    }

    fn start_content_identity_restore(
        &mut self,
        ctx: &egui::Context,
        selected: Vec<crate::content_identity::SelectedRestore>,
        declined: Vec<crate::content_identity::DeclinedRestore>,
    ) {
        if self.book_structural_op.is_some() {
            return;
        }
        if selected.is_empty() && declined.is_empty() {
            return;
        }
        if self.content_identity_restore_pending.is_some() {
            crate::logger::log(
                "content_identity: restore request ignored while another restore is active"
                    .to_string(),
            );
            return;
        }
        if !self.admit_book_append_followup_mutation() {
            return;
        }
        if crate::perf::is_enabled() {
            crate::perf::event(
                "content_identity",
                "restore_enqueue",
                self.current_folder.as_ref().and_then(|path| path.to_str()),
                self.input_seq,
                &[
                    ("restores", serde_json::Value::from(selected.len())),
                    ("declines", serde_json::Value::from(declined.len())),
                ],
            );
        }
        match ContentIdentityRestorePending::spawn(
            selected,
            declined,
            self.input_seq,
            self.settings.sidecar_backup_enabled,
        ) {
            Ok(pending) => {
                self.content_identity_restore_pending = Some(pending);
                ctx.request_repaint_after(POLL_INTERVAL);
            }
            Err(error) => {
                crate::logger::log(format!(
                    "content_identity: restore thread spawn failed: {error}"
                ));
                self.show_feedback_warning("編集内容の復元を開始できませんでした".to_string());
            }
        }
    }

    pub(crate) fn poll_content_identity_restore(&mut self, ctx: &egui::Context) {
        let event = self
            .content_identity_restore_pending
            .as_ref()
            .map(ContentIdentityRestorePending::try_recv);
        let report = match event {
            Some(Ok(report)) => report,
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.content_identity_restore_pending = None;
                self.apply_content_identity_store_mutations(
                    crate::rename_key_migration::StoreMutationEffects::
                        for_content_identity_index_stale(),
                );
                crate::logger::log("content_identity: restore thread disconnected".to_string());
                self.show_feedback_warning("編集内容の復元が中断されました".to_string());
                return;
            }
            Some(Err(mpsc::TryRecvError::Empty)) => {
                ctx.request_repaint_after(POLL_INTERVAL);
                return;
            }
            None => return,
        };
        self.content_identity_restore_pending = None;

        // Successful restores publish ledger entries incrementally below; they
        // do not require an authoritative ledger reload. Captions are shared
        // across viewer contexts and must still reflect the committed copies.
        self.apply_auto_tag_store_effects(&report.store_mutations);
        if report.store_mutations.loop_anim_index_stale() {
            self.loop_anim_index_stale = true;
        }
        if report.store_mutations.combine_index_stale() {
            self.image_combine.index.mark_stale();
        }
        self.caption_display.invalidate_rotation_keys(
            report
                .store_mutations
                .rotation_keys()
                .iter()
                .map(String::as_str),
        );
        if report.store_mutations.derived_text_changed() {
            self.notify_derived_text_changed();
        }
        if report.store_mutations.caption_display_stale() {
            self.caption_display.clear();
            self.auto_tag_display.clear();
        }

        self.advance_collection_thumbnail_source_epoch_for_pin_commit(
            report.committed_thumbnail_pins,
            "content_identity_restore",
        );
        let restored = report.ledger_entries.len();
        let failures = report.errors.len();
        crate::logger::log(format!(
            "content_identity: restore completed requested={} restored={} declined={} errors={} database_opens={}",
            report.requested_restores,
            restored,
            report.requested_declines,
            failures,
            report.database_opens
        ));
        if restored != report.requested_restores {
            // STORES copy が edit_origin の destination 行を commit した後、promotion だけが
            // 失敗した部分成功では ledger_entries に増分通知が無い。件数不一致を曖昧な
            // per-key 推測で埋めず、authoritative snapshot を引き直す。
            self.apply_content_identity_store_mutations(
                crate::rename_key_migration::StoreMutationEffects::for_content_identity_index_stale(
                ),
            );
        }
        self.apply_content_identity_ledger_updates(report.ledger_entries);
        if report.requested_restores > 0 {
            self.reload_book_resume_meters();
        }
        self.apply_content_restore_sidecar_mirrors(report.sidecar_mirrors, report.sidecar_bases);
        self.apply_content_restore_presence(report.presence);
        if report.requested_restores > 0 {
            self.finish_content_identity_restore(report.errors, &report.destination_tag_keys);
        } else if !report.errors.is_empty() {
            self.show_feedback_error(format!(
                "確認結果の保存に失敗しました ({} 件)",
                report.errors.len()
            ));
        }
    }

    /// Worker が DB の最終状態から作った edit bundle と disk から読んだ base を、既存の
    /// in-memory sidecar owner へ反映する。ここでは disk を読まず、flush も従来どおり
    /// `flush_all_sidecars` の既存境界だけが行う。
    pub(crate) fn apply_content_restore_sidecar_mirrors(
        &mut self,
        mirrors: Vec<crate::content_identity::RestoreSidecarMirror>,
        sidecar_bases: Vec<crate::sidecar::SidecarFile>,
    ) {
        if !self.settings.sidecar_backup_enabled {
            return;
        }
        merge_content_restore_sidecars(&mut self.sidecars, mirrors, sidecar_bases);
    }

    /// Worker が直接更新した destination page について、DB の miss まで materialize する
    /// read-once cache だけを page key 単位で失効させる。idx-keyed page state と rating / tags
    /// は後続の `finish_book_page_edit_mapping` が既存の ownership 境界で処理する。
    pub(crate) fn invalidate_content_restore_destination_caches(
        &mut self,
        presence: &crate::content_identity::RestorePresence,
    ) {
        // `comic_docs` の空 Vec は「DB 読込済み・row なし」の sentinel。restore が作った row を
        // 隠したまま保存すると ComicDb::set(empty) がその row を削除するため、実際に comic row
        // がある destination key だけを未読へ戻す。
        for key in &presence.comics {
            self.comic_docs.remove(key);
        }

        // rotation_cache も Rotation::None を cache する。現在 items に materialize 済みの
        // destination だけを外し、次の get_rotation で DB から再読込させる。
        let rotation_indices = (0..self.items.len())
            .filter(|&idx| {
                self.rotation_key_for_idx(idx)
                    .is_some_and(|key| presence.rotations.contains_key(&key))
            })
            .collect::<Vec<_>>();
        for idx in rotation_indices {
            self.remove_rotation_cache_entry_for_reload(idx);
        }

        // edit_preview_cache.db も worker が App service の event を通らず更新する。すでに raw / old
        // preview を materialize した destination thumbnail だけを通常の再要求経路へ戻す。
        let thumbnail_indices = (0..self.items.len())
            .filter(|&idx| {
                self.page_path_key(idx)
                    .is_some_and(|key| presence.page_edits.contains(&key))
                    || self
                        .thumb_edit_preview_keys
                        .get(&idx)
                        .is_some_and(|key| presence.page_edits.contains(key))
            })
            .collect::<Vec<_>>();
        for idx in thumbnail_indices {
            self.evict_thumbnail_for_reload(idx);
        }
    }

    /// グリッド badge / smart-folder 集計が参照する global page-key presence を増分反映する。
    pub(crate) fn apply_content_restore_presence(
        &mut self,
        presence: crate::content_identity::RestorePresence,
    ) {
        self.invalidate_content_restore_destination_caches(&presence);
        self.adjusted_page_keys.extend(presence.adjusted);
        self.mask_page_keys.extend(presence.masks);
        self.conceal_page_keys.extend(presence.conceals);
        self.local_adjust_page_keys
            .extend(presence.local_adjustments);
        self.comic_page_keys.extend(presence.comics);
        self.update_rotation_page_owner(presence.rotations);
        self.export_crop_page_keys.extend(presence.crops);
    }

    /// 復元完了後の idx-keyed edit state と rating / tag cache の共通 invalidation。
    /// A3b は worker report の sidecar / presence を適用した後にこの関数を呼ぶ。
    pub(crate) fn finish_content_identity_restore(
        &mut self,
        errors: Vec<String>,
        destination_tag_keys: &std::collections::HashSet<String>,
    ) {
        // Detection / prompt は通常の物理フォルダ一覧だけで始まる。ただし restore worker の
        // 完了までに view が変わる可能性もあるため、完了時にも同じ authoritative predicate で
        // search / snapshot 等を除外する。prefix は rename 完了と同じく current_folder を使う。
        if self.is_physical_folder_listing()
            && let Some(folder) = self.current_folder.clone()
        {
            self.rehydrate_page_edit_state_for_current_items(&folder);
        } else if self.page_edit_snapshot.is_some() {
            // The restore worker's page-edit write guard wakes the keyed owner. Keep the
            // accepted projection until its scoped notification is reconciled; an unrelated
            // restore must not clear this virtual listing.
            if let Some(ctx) = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.repaint_context() {
                self.poll_page_edit_reconciliation(&ctx);
            }
        } else {
            self.clear_page_edit_state();
        }
        let rating_matches = |key: &str| key_matches_scope(key, destination_tag_keys);
        self.finish_book_page_edit_mapping_after_idx_refresh("restore", errors, &rating_matches);
        // One synchronous tag DB read per context, limited to the restored files.
        let started = crate::perf::is_enabled().then(std::time::Instant::now);
        self.refresh_tags_matching_for_contexts(&|key| destination_tag_keys.contains(key));
        if let Some(started) = started {
            crate::perf::event(
                "content_identity",
                "restore_tag_refresh",
                None,
                0,
                &[
                    (
                        "targets",
                        serde_json::Value::from(destination_tag_keys.len()),
                    ),
                    (
                        "ms",
                        serde_json::Value::from(started.elapsed().as_secs_f64() * 1000.0),
                    ),
                ],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn section1373_content_restore_job_admits_before_spawn_and_undo_keeps_prompt() {
        use crate::app::book_append_producer_tests::{
            FOLLOWUP_PHASES, assert_followup_terminal, followup_fixture,
        };
        for phase in FOLLOWUP_PHASES {
            let (mut app, append, worker) = followup_fixture(phase);
            let ctx = egui::Context::default();
            app.start_content_identity_restore(
                &ctx,
                vec![],
                vec![crate::content_identity::DeclinedRestore {
                    full_hash: "hash".into(),
                    target_key: "target".into(),
                }],
            );
            assert_eq!(
                app.content_identity_restore_pending.is_some(),
                phase != "undo"
            );
            assert_followup_terminal(&mut app, &append, worker, phase);
        }
        let (mut app, append, _worker) = followup_fixture("undo");
        app.content_restore_prompt = Some(super::ContentRestorePrompt {
            candidates: vec![],
            ui_rows: vec![],
            dont_ask_again: true,
        });
        app.handle_content_restore_prompt_action(
            &egui::Context::default(),
            super::ContentRestorePromptAction::Restore,
        );
        assert!(app.content_restore_prompt.is_some());
        assert!(app.settings.edit_restore_prompt_enabled);
        assert_eq!(app.book_append_undo_revision, append.accepted_revision);
    }

    use super::*;
    use std::path::{Path, PathBuf};

    fn set_physical_folder_listing(app: &mut App, folder: &Path) {
        app.current_folder = Some(folder.to_path_buf());
        app.normal_folder_omitted_entries = Some(crate::app::NormalFolderOmittedEntries {
            folder: folder.to_path_buf(),
            omitted: Default::default(),
        });
        app.top_level_grid_view
            .replace_surface(crate::app::top_level_grid_view::TopLevelGridSurface::Folder);
    }

    fn seed_restored_idx_page_edits(
        app: &mut App,
        target: &Path,
    ) -> (String, crate::export_crop::CropSettings) {
        let key = crate::path_key::normalize_keep_drive(target);
        let layers = vec![local_adjust_core::LocalAdjustmentLayer::new(
            "restored",
            local_adjust_core::LocalMask::Full,
            local_adjust_core::LocalEffect::None,
        )];
        app.local_adjust_db
            .as_ref()
            .unwrap()
            .set_layers(&key, &layers)
            .unwrap();
        app.conceal_db
            .as_ref()
            .unwrap()
            .set(&key, &[true], &[], 1, 1)
            .unwrap();
        let crop = crate::export_crop::CropSettings {
            rect: crate::export_crop::CropRect {
                min_x: 0.1,
                min_y: 0.2,
                max_x: 0.8,
                max_y: 0.9,
            },
            aspect_mode: crate::export_crop::CropAspectMode::Free,
            source_size: Some([100, 100]),
        };
        app.export_crop_db
            .as_ref()
            .unwrap()
            .set(&key, crop)
            .unwrap();
        (key, crop)
    }

    fn candidate(name: &str) -> crate::content_identity::RestoreCandidate {
        let target_path = PathBuf::from(format!("C:/copied/{name}.png"));
        crate::content_identity::RestoreCandidate {
            epub_source_state: None,
            target_key: crate::path_key::normalize_keep_drive(&target_path),
            target_path,
            target_kind: crate::content_identity::ContentKind::Image,
            full_hash: format!("full-{name}"),
            sources: vec![crate::content_identity::RestoreSourceCandidate {
                file_key: format!("c:/original/{name}.png"),
                path: PathBuf::from(format!("C:/original/{name}.png")),
                kind: crate::content_identity::ContentKind::Image,
                last_edit_at: 10,
                source_exists: true,
            }],
        }
    }

    #[test]
    fn book_structure_requested_and_running_keep_restore_prompt_and_reject_new_restore() {
        for running in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            app.settings.edit_restore_prompt_enabled = true;
            app.rename_migration_journal_admission =
                crate::app::RenameMigrationJournalAdmission::Durable;
            let _worker = if running {
                let (tx, rx) = mpsc::channel();
                app.book_structural_op = Some(
                    crate::app::book_structural_op::BookStructuralOp::running_for_test(
                        rx,
                        crate::books::BookOpIntent::SourceMutation,
                        crate::app::book_structural_op::Completion::Manager,
                    ),
                );
                Some(tx)
            } else {
                assert!(app.request_book_structural_op(
                    &ctx,
                    "restore-prompt-structure-test",
                    crate::books::BookOpIntent::SourceMutation,
                    crate::app::book_structural_op::Completion::Manager,
                    || unreachable!("Requested is not polled in this input test"),
                ));
                None
            };
            // Model a detection reply published after structural admission.
            let target = app.tmp.path().join("copied").join("target.png");
            let (key, crop) = seed_restored_idx_page_edits(&mut app, &target);
            let layers_before = app.local_adjust_db.as_ref().unwrap().get_layers(&key);
            let mut found = candidate("target");
            found.target_path = target;
            found.target_key = key.clone();
            app.set_content_restore_candidates(vec![found]);
            let prompt = app.content_restore_prompt.as_mut().unwrap();
            prompt.dont_ask_again = true;
            prompt.ui_rows[0].selected = false;
            let rows = prompt.ui_rows.clone();
            let candidate_key = prompt.candidates[0].target_key.clone();
            let revision = app.book_append_undo_revision;
            assert!(!app.content_restore_window_visible());
            app.handle_content_restore_prompt_action(&ctx, ContentRestorePromptAction::Restore);
            let retained = app.content_restore_prompt.as_ref().unwrap();
            assert_eq!(retained.ui_rows, rows);
            assert_eq!(retained.candidates[0].target_key, candidate_key);
            assert!(retained.dont_ask_again);
            assert!(app.settings.edit_restore_prompt_enabled);
            assert_eq!(app.book_append_undo_revision, revision);
            assert!(app.content_identity_restore_pending.is_none());
            // The lower request seam also refuses direct new restore batches.
            app.start_content_identity_restore(
                &ctx,
                vec![],
                vec![crate::content_identity::DeclinedRestore {
                    full_hash: "must-not-record-decline".into(),
                    target_key: key.clone(),
                }],
            );
            assert!(app.content_identity_restore_pending.is_none());
            assert_eq!(
                app.local_adjust_db.as_ref().unwrap().get_layers(&key),
                layers_before
            );
            assert_eq!(app.export_crop_db.as_ref().unwrap().get(&key), Some(crop));
            app.book_structural_op = None;
            assert!(app.content_restore_window_visible());
            assert_eq!(app.content_restore_prompt.as_ref().unwrap().ui_rows, rows);
        }
    }

    #[test]
    fn rename1227_restore_prompt_changes_only_missing_source_display() {
        for exists in [false, true] {
            let mut row = candidate("target");
            // Candidate paths come from ledger keys, which only use forward slashes.
            let path = PathBuf::from("C:/original/b (前の項目 20261224-002017).jpg");
            row.sources[0].path = path.clone();
            row.sources[0].file_key = crate::path_key::normalize_keep_drive(&path);
            row.sources[0].source_exists = exists;
            let source = row.sources[0].clone();
            let prompt = ContentRestorePrompt::from_candidates(vec![row]).unwrap();
            let expected = if exists {
                path.as_path()
            } else {
                Path::new("C:/original/b.jpg")
            };
            assert_eq!(
                prompt.ui_rows[0].sources[0].path,
                expected.display().to_string()
            );
            let ContentRestorePromptDecision::Restore { selected, .. } =
                prompt.decide(ContentRestorePromptAction::Restore)
            else {
                panic!("restore must select the source");
            };
            assert_eq!(selected[0].source.path, source.path);
            assert_eq!(selected[0].source.file_key, source.file_key);
        }
    }

    #[test]
    fn rename1227_restore_prompt_keeps_colliding_parked_names() {
        for existing_original in [false, true] {
            let mut row = candidate("target");
            let mut first = row.sources[0].clone();
            first.path = PathBuf::from("C:/original/b (前の項目 20261224-002017).jpg");
            first.source_exists = false;
            let mut second = first.clone();
            second.path = if existing_original {
                PathBuf::from(r"c:\ORIGINAL\B.JPG")
            } else {
                PathBuf::from(r"c:\ORIGINAL\B (前の項目 20261224-002018).JPG")
            };
            second.source_exists = existing_original;
            row.sources = vec![first, second];
            let prompt = ContentRestorePrompt::from_candidates(vec![row]).unwrap();
            for (source, ui) in prompt.candidates[0]
                .sources
                .iter()
                .zip(&prompt.ui_rows[0].sources)
            {
                assert_eq!(ui.path, source.path.display().to_string());
            }
        }
    }

    #[cfg(windows)]
    fn check_restore_tag_completion(other_context: bool) {
        use crate::grid_item::GridItem;
        let mut env = crate::app::tests::phase_c_support::setup_app();
        let paths: Vec<_> = ["target.jpg", "untouched.jpg", "empty.jpg", "target.jpg.bak"]
            .iter()
            .map(|name| env.tmp.path().join(name))
            .collect();
        let app = &mut env.app;
        for index in [1, 3] {
            app.tags_db
                .as_mut()
                .unwrap()
                .set_item_tags(
                    &crate::tags_db::item_key_for_path(&paths[index]),
                    [format!("old{index}")],
                    crate::tags_db::source::EDIT,
                )
                .unwrap();
        }
        let install = |owner: &mut App| {
            owner.items = paths.iter().cloned().map(GridItem::Image).collect();
            owner.items[1] = GridItem::Folder(paths[1].clone());
            owner.hydrate_tags_cache_for_paths(&paths);
            for index in [1, 3] {
                owner.set_tags_cache_entry(
                    crate::tags_db::item_key_for_path(&paths[index]),
                    vec![format!("#cached{index}")],
                );
            }
        };
        install(app);
        if other_context {
            app.build_window_context_for_test(122705, install);
        }
        assert!(app.tags_cache[&crate::tags_db::item_key_for_path(&paths[0])].is_empty());
        app.tags_db
            .as_mut()
            .unwrap()
            .set_item_tags(
                &crate::tags_db::item_key_for_path(&paths[0]),
                ["restored"],
                crate::tags_db::source::EDIT,
            )
            .unwrap();
        let (tx, rx) = mpsc::channel();
        // DB copy succeeded but ledger promotion failed: no ledger_entries.
        tx.send(crate::content_identity::ContentRestoreReport {
            requested_restores: 1,
            destination_tag_keys: [crate::tags_db::item_key_for_path(&paths[0])].into(),
            errors: vec!["ledger promotion failed".into()],
            ..Default::default()
        })
        .unwrap();
        app.content_identity_restore_pending = Some(ContentIdentityRestorePending { rx });
        app.poll_content_identity_restore(&egui::Context::default());
        let assert_tags = |owner: &mut App| {
            for (index, expected) in [
                vec!["#restored"],
                vec!["#cached1"],
                vec![],
                vec!["#cached3"],
            ]
            .iter()
            .enumerate()
            {
                let actual = owner
                    .tags_cache
                    .get(&crate::tags_db::item_key_for_path(&paths[index]))
                    .expect("all cached items must remain present");
                assert_eq!(actual, expected);
            }
        };
        assert_tags(app);
        if other_context {
            app.with_window_viewer_context_state(122705, assert_tags)
                .unwrap();
        }
    }

    #[test]
    #[cfg(windows)]
    fn rename1227_restore_completion_reloads_target_tags_and_preserves_other_items() {
        check_restore_tag_completion(false);
    }

    #[test]
    #[cfg(windows)]
    fn rename1227_restore_completion_refreshes_all_viewer_contexts() {
        check_restore_tag_completion(true);
    }

    #[test]
    fn close_records_nothing_and_the_same_candidates_can_prompt_again() {
        let candidates = vec![candidate("a")];
        let prompt = ContentRestorePrompt::from_candidates(candidates.clone()).unwrap();
        let decision = prompt.decide(ContentRestorePromptAction::Close);

        assert!(matches!(
            decision,
            ContentRestorePromptDecision::Close {
                disable_future_prompts: false
            }
        ));
        assert!(ContentRestorePrompt::from_candidates(candidates).is_some());
    }

    #[test]
    fn escape_produces_the_same_close_decision_with_and_without_dont_ask_again() {
        for disable_future_prompts in [false, true] {
            let mut prompt = ContentRestorePrompt::from_candidates(vec![candidate("escape")])
                .expect("candidate must create a prompt");
            prompt.dont_ask_again = disable_future_prompts;
            let close_decision = prompt.clone().decide(ContentRestorePromptAction::Close);
            let escape_action =
                crate::ui_dialogs::content_restore::resolve_content_restore_prompt_action(
                    true, None,
                )
                .expect("Escape must resolve to an action");
            let escape_decision = prompt.decide(escape_action);

            for decision in [close_decision, escape_decision] {
                assert!(matches!(
                    decision,
                    ContentRestorePromptDecision::Close {
                        disable_future_prompts: actual
                    } if actual == disable_future_prompts
                ));
            }
        }
    }

    #[test]
    fn restore_records_only_unchecked_rows_as_declined() {
        let mut prompt =
            ContentRestorePrompt::from_candidates(vec![candidate("off"), candidate("on")]).unwrap();
        prompt.ui_rows[0].selected = false;
        let decision = prompt.decide(ContentRestorePromptAction::Restore);

        let ContentRestorePromptDecision::Restore {
            selected, declined, ..
        } = decision
        else {
            panic!("restore action must produce a batch");
        };
        assert_eq!(selected.len(), 1);
        assert!(selected[0].candidate.target_key.ends_with("/on.png"));
        assert_eq!(declined.len(), 1);
        assert!(declined[0].target_key.ends_with("/off.png"));
    }

    #[test]
    fn choosing_another_source_changes_the_source_used_for_restore() {
        let mut candidate = candidate("target");
        candidate.sources = vec![
            crate::content_identity::RestoreSourceCandidate {
                file_key: "c:/original/z.png".to_string(),
                path: PathBuf::from("C:/original/z.png"),
                kind: crate::content_identity::ContentKind::Image,
                last_edit_at: 0,
                source_exists: false,
            },
            crate::content_identity::RestoreSourceCandidate {
                file_key: "c:/original/a.png".to_string(),
                path: PathBuf::from("C:/original/a.png"),
                kind: crate::content_identity::ContentKind::Image,
                last_edit_at: 0,
                source_exists: true,
            },
        ];
        let mut prompt = ContentRestorePrompt::from_candidates(vec![candidate]).unwrap();
        assert_eq!(prompt.ui_rows[0].sources[0].path, "C:/original/a.png");
        prompt.ui_rows[0].source_index = 1;

        let decision = prompt.decide(ContentRestorePromptAction::Restore);
        let ContentRestorePromptDecision::Restore { selected, .. } = decision else {
            panic!("restore action must produce a batch");
        };

        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].source.file_key, "c:/original/z.png");
        assert!(!selected[0].source.source_exists);
    }

    #[test]
    fn dont_ask_again_disables_the_a2_setting_gate() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.edit_restore_prompt_enabled = true;
        app.content_identity_ledger_state =
            crate::content_identity::ContentIdentityLedgerState::Ready;
        let (pending, cancel) =
            crate::content_identity::ContentIdentityDetectionPending::for_test(None);
        app.content_identity_detection_pending = Some(pending);
        let (backfill, backfill_cancel) =
            crate::content_identity::ContentIdentityBackfillPending::for_test();
        app.content_identity_backfill_pending = Some(backfill);
        app.set_content_restore_candidates(vec![candidate("pending")]);

        assert!(app.apply_content_restore_disable_choice_to_runtime(true));
        assert!(!app.settings.edit_restore_prompt_enabled);
        assert!(cancel.load(std::sync::atomic::Ordering::Acquire));
        assert!(backfill_cancel.load(std::sync::atomic::Ordering::Acquire));
        assert!(app.content_identity_detection_pending.is_none());
        assert!(app.content_identity_backfill_pending.is_none());
        assert!(app.content_restore_prompt.is_none());
        assert_eq!(
            app.content_identity_ledger_state,
            crate::content_identity::ContentIdentityLedgerState::Disabled
        );
        assert!(!app.apply_content_restore_disable_choice_to_runtime(true));
    }

    #[test]
    fn sidecar_mirror_merges_worker_loaded_base_without_ui_io() {
        let folder = PathBuf::from("C:/copied");
        let mut cached = crate::sidecar::SidecarFile::new(folder.clone());
        cached.set_tags("target.png", ["current"]);
        let mut stale_worker_base = crate::sidecar::SidecarFile::new(folder.clone());
        stale_worker_base.set_tags("target.png", ["stale"]);
        let mirror = crate::content_identity::RestoreSidecarMirror {
            folder: folder.clone(),
            rel_key: "target.png".to_string(),
            entry: crate::sidecar::SidecarEntry {
                adjust: Some(crate::adjustment::AdjustParams::default()),
                ..crate::sidecar::SidecarEntry::default()
            },
        };
        let mut sidecars = std::collections::HashMap::from([(folder.clone(), cached)]);

        merge_content_restore_sidecars(&mut sidecars, vec![mirror], vec![stale_worker_base]);

        let entry = sidecars[&folder].items().get("target.png").unwrap();
        assert!(entry.adjust.is_some());
        assert_eq!(
            entry.tags.as_deref(),
            Some(["#current".to_string()].as_slice())
        );
    }

    #[test]
    fn loop_anim_restore_completion_marks_index_stale_without_starting_ledger_reload() {
        let mut app = crate::app::setup_app_for_test();
        if let Some(pending) = app.content_identity_index_load_pending.take() {
            pending.cancel();
        }
        app.settings.edit_restore_prompt_enabled = true;
        app.content_identity_ledger_state =
            crate::content_identity::ContentIdentityLedgerState::Ready;
        app.loop_anim_index_stale = false;
        let mut effects = crate::rename_key_migration::StoreMutationEffects::default();
        effects.record_rows_changed(
            crate::rename_key_migration::STORES
                .iter()
                .find(|s| s.table == "loop_anim_recipes")
                .unwrap(),
            1,
        );
        let (tx, rx) = mpsc::channel();
        tx.send(crate::content_identity::ContentRestoreReport {
            store_mutations: effects.clone(),
            ..Default::default()
        })
        .unwrap();
        app.content_identity_restore_pending = Some(ContentIdentityRestorePending { rx });
        app.poll_content_identity_restore(&egui::Context::default());
        assert!(app.loop_anim_index_stale);
        assert!(app.content_identity_index_load_pending.is_none());
        app.loop_anim_index_stale = false;
        app.apply_content_identity_store_mutations(effects);
        assert!(app.loop_anim_index_stale);
    }

    #[test]
    fn image_combine_restore_completion_reloads_recipe_index_without_ledger_reload() {
        let mut app = crate::app::setup_app_for_test();
        if let Some(pending) = app.content_identity_index_load_pending.take() {
            pending.cancel();
        }
        app.settings.edit_restore_prompt_enabled = true;
        app.content_identity_ledger_state =
            crate::content_identity::ContentIdentityLedgerState::Ready;
        app.image_combine
            .index
            .set_keys_for_test(Default::default());
        let output = app.tmp.path().join("restored.png");
        let recipe = crate::image_combine::CombineRecipe {
            v: 1,
            options: Default::default(),
            format: crate::image_combine::CombineFormat::Png,
            items: vec![crate::image_combine::CombineItemSpec {
                composition_identity: None,
                annotation_space: None,
                source: crate::image_combine::CombineSourceRef::File {
                    path: app.tmp.path().join("source.png"),
                },
                label_override: None,
            }],
        };
        let data_dir = app.tmp.path().to_path_buf();
        crate::image_combine::store::save_recipe(&data_dir, &output, &recipe).unwrap();
        let mut effects = crate::rename_key_migration::StoreMutationEffects::default();
        effects.record_rows_changed(
            crate::rename_key_migration::STORES
                .iter()
                .find(|descriptor| descriptor.file == "combine.db")
                .unwrap(),
            1,
        );
        let (tx, rx) = mpsc::channel();
        tx.send(crate::content_identity::ContentRestoreReport {
            store_mutations: effects,
            ..Default::default()
        })
        .unwrap();
        app.content_identity_restore_pending = Some(ContentIdentityRestorePending { rx });
        let ctx = egui::Context::default();
        app.poll_content_identity_restore(&ctx);
        assert!(app.content_identity_index_load_pending.is_none());
        let key = crate::adjustment_db::normalize_path(&output);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !app.image_combine.index.contains_or_unloaded(&key) {
            assert!(app.image_combine.index.poll(&data_dir, &ctx).is_none());
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
    }

    #[test]
    fn caption_restore_completion_clears_shared_display_without_ledger_reload() {
        let mut app = crate::app::setup_app_for_test();
        let index_data = app.tmp.path().join("caption-index");
        let derived_text_epoch = app.derived_text_epoch_for_test(&index_data);
        // Model a completed startup load, with no earlier loader still owned.
        if let Some(pending) = app.content_identity_index_load_pending.take() {
            pending.cancel();
        }
        assert!(app.content_identity_index_load_pending.is_none());
        app.settings.edit_restore_prompt_enabled = true;
        app.content_identity_ledger_state =
            crate::content_identity::ContentIdentityLedgerState::Ready;
        let descriptor = crate::rename_key_migration::STORES
            .iter()
            .find(|descriptor| descriptor.file == "ai_caption.db")
            .unwrap();
        let mut effects = crate::rename_key_migration::StoreMutationEffects::default();
        effects.record_rows_changed(descriptor, 1);
        // STORES also copies the identity ledger during real restores. The
        // successful completion must keep its incremental adoption contract.
        effects.merge(
            crate::rename_key_migration::StoreMutationEffects::for_content_identity_index_stale(),
        );
        let mut mutations = vec![Default::default(), effects];
        for file in ["folder_thumb_pins.db", "video_pins.db"] {
            let descriptor = crate::rename_key_migration::STORES
                .iter()
                .find(|descriptor| descriptor.file == file)
                .unwrap();
            let mut pins = crate::rename_key_migration::StoreMutationEffects::default();
            pins.record_rows_changed(descriptor, 1);
            mutations.push(pins);
        }
        for mutation in mutations {
            app.caption_display.seed_for_test("c:/images/restored.jpg");
            app.caption_display
                .seed_for_test("d:/images/other-viewer.jpg");
            let epoch = app.caption_display.epoch_for_test();
            let before = derived_text_epoch.load(std::sync::atomic::Ordering::Acquire);
            let (tx, rx) = mpsc::channel();
            tx.send(crate::content_identity::ContentRestoreReport {
                // An actual store commit owns invalidation even without any
                // requested restore/decline count in the terminal report.
                store_mutations: mutation.clone(),
                ..Default::default()
            })
            .unwrap();
            app.content_identity_restore_pending = Some(ContentIdentityRestorePending { rx });

            app.poll_content_identity_restore(&egui::Context::default());

            assert_eq!(
                derived_text_epoch.load(std::sync::atomic::Ordering::Acquire),
                before + u64::from(mutation.derived_text_changed())
            );
            assert!(app.content_identity_restore_pending.is_none());
            assert!(app.content_identity_index_load_pending.is_none());
            assert_eq!(
                app.content_identity_ledger_state,
                crate::content_identity::ContentIdentityLedgerState::Ready,
            );
            if mutation.caption_display_stale() {
                assert!(
                    !app.caption_display
                        .contains_for_test("c:/images/restored.jpg")
                );
                assert!(
                    !app.caption_display
                        .contains_for_test("d:/images/other-viewer.jpg")
                );
                assert_ne!(app.caption_display.epoch_for_test(), epoch);
            } else {
                assert!(
                    app.caption_display
                        .contains_for_test("c:/images/restored.jpg")
                );
                assert!(
                    app.caption_display
                        .contains_for_test("d:/images/other-viewer.jpg")
                );
                assert_eq!(app.caption_display.epoch_for_test(), epoch);
            }
        }
    }

    #[test]
    fn restore_pin_commit_report_advances_collection_epoch_without_touching_maps() {
        let mut app = crate::app::setup_app_for_test();
        let pin_key = "c:/books/unrelated.zip".to_string();
        let pin = crate::folder_thumb_pins::FolderPinSource::ZipEntry {
            zip_rel: String::new(),
            entry: "cover.jpg".to_string(),
        };
        app.folder_pin_map
            .insert(pin_key.clone(), pin.clone().into());
        let ctx = egui::Context::default();
        let epoch = app.collection_thumbnail_source_epoch;
        for (changes, expected_epoch) in [(0, epoch), (2, epoch.wrapping_add(1))] {
            let (tx, rx) = mpsc::channel();
            tx.send(crate::content_identity::ContentRestoreReport {
                committed_thumbnail_pins: changes,
                // Partial restore failures must still publish successful pin commits.
                errors: (changes != 0)
                    .then(|| "later store failed".to_string())
                    .into_iter()
                    .collect(),
                ..Default::default()
            })
            .unwrap();
            app.content_identity_restore_pending = Some(ContentIdentityRestorePending { rx });
            app.poll_content_identity_restore(&ctx);
            assert_eq!(app.collection_thumbnail_source_epoch, expected_epoch);
            assert_eq!(
                app.folder_pin_map.get(&pin_key).map(|pin| &pin.source),
                Some(&pin)
            );
            assert_eq!(app.folder_pin_map[&pin_key].cover_crop, None);
        }
    }

    /// `edit_preview_close` の実ログで観測された退行: restore worker が DB へコピーした
    /// conceal / local-adjust / export-crop は、フォルダ再読込なしで current idx に見えること。
    #[test]
    fn restore_completion_rehydrates_idx_page_edits_without_folder_reload() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("restored");
        let target = folder.join("page.png");
        app.items = vec![crate::grid_item::GridItem::Image(target.clone())];
        set_physical_folder_listing(&mut app, &folder);
        let (key, crop) = seed_restored_idx_page_edits(&mut app, &target);

        // Worker は App の idx maps を通らず DB と path-keyed presence report を更新する。
        let mut presence = crate::content_identity::RestorePresence::default();
        presence.local_adjustments.insert(key.clone());
        presence.conceals.insert(key.clone());
        presence.crops.insert(key.clone());
        app.apply_content_restore_presence(presence);
        app.finish_content_identity_restore(Vec::new(), &Default::default());

        let has_source_edits = app.local_adjust_pages.contains(&0)
            || app.mask_pages.contains(&0)
            || app.conceal_pages.contains(&0);
        let has_crop = app.export_crop_pages.contains(&0);
        assert!(
            has_source_edits,
            "restore completion must make has_source_edits=true without a folder reload"
        );
        assert!(
            app.local_adjust_pages.contains(&0),
            "restored local adjustment presence must be idx-keyed immediately"
        );
        assert!(
            app.conceal_pages.contains(&0),
            "restored concealment presence must be idx-keyed immediately"
        );
        assert!(
            has_crop,
            "restore completion must make has_crop=true without a folder reload"
        );
        assert_eq!(app.export_crop_page_settings.get(&0), Some(&crop));
        assert!(app.export_crop_page_keys.contains(&key));
        assert!(
            app.local_adjust_page_layers.is_empty(),
            "large local-adjust JSON remains lazy after rehydrate"
        );
    }

    #[test]
    fn restore_completion_does_not_rehydrate_search_view_overlays() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("restored");
        let target = folder.join("page.png");
        app.items = vec![crate::grid_item::GridItem::Image(target.clone())];
        set_physical_folder_listing(&mut app, &folder);
        seed_restored_idx_page_edits(&mut app, &target);
        app.top_level_grid_view.replace_surface(
            crate::app::top_level_grid_view::TopLevelGridSurface::Search(
                crate::app::top_level_grid_view::TopLevelSearchView::Global,
            ),
        );
        app.local_adjust_pages.insert(0);
        app.conceal_pages.insert(0);
        app.export_crop_pages.insert(0);

        app.finish_content_identity_restore(Vec::new(), &Default::default());

        assert!(app.local_adjust_pages.is_empty());
        assert!(app.conceal_pages.is_empty());
        assert!(app.export_crop_pages.is_empty());
        assert!(app.export_crop_page_settings.is_empty());
    }
}
