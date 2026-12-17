//! 「表示」は既に開いている窓を前面へ戻す。原因調査用の観測もこの入口に限る。
use eframe::egui;
use std::sync::LazyLock;

pub(crate) static VIDEO_UPSCALE_TASKS_ID: LazyLock<egui::Id> =
    LazyLock::new(|| egui::Id::unique("video_upscale_tasks_window"));
pub(crate) static AUTO_TAG_PROGRESS_ID: LazyLock<egui::Id> =
    LazyLock::new(|| egui::Id::unique("auto_tag_job_progress"));
pub(crate) static CAPTION_PROGRESS_ID: LazyLock<egui::Id> =
    LazyLock::new(|| egui::Id::unique("caption_job_progress"));
pub(crate) static TRANSCRIPT_PROGRESS_ID: LazyLock<egui::Id> =
    LazyLock::new(|| egui::Id::unique("transcript_job_progress"));

fn visible_top_middle(ctx: &egui::Context) -> Option<egui::LayerId> {
    ctx.memory(|memory| {
        memory
            .layer_ids()
            .filter(|layer| {
                layer.order == egui::Order::Middle
                    && memory.areas().is_visible(layer)
                    && memory.areas().parent_layer(*layer).is_none()
            })
            .last()
    })
}

pub(crate) fn show(ctx: &egui::Context, open: &mut bool, id: egui::Id, command: &'static str) {
    if *open {
        let layer = egui::LayerId::new(egui::Order::Middle, id);
        let (rect, visible) = ctx.memory(|memory| {
            (
                memory.area_rect(id),
                memory.areas().visible_last_frame(&layer),
            )
        });
        let collapsed = egui::collapsing_header::CollapsingState::load(ctx, id.with("collapsing"))
            .map(|state| !state.is_open());
        crate::logger::log(format!(
            "modeless re-show command={command} rect={rect:?} content_rect={:?} visible_last_frame={visible} collapsed={collapsed:?} topmost_middle={}",
            ctx.content_rect(),
            visible_top_middle(ctx) == Some(layer),
        ));
        ctx.move_to_top(layer);
        let frame = ctx.cumulative_frame_nr();
        ctx.data_mut(|data| data.insert_temp(id.with("reshow_order_check"), (command, frame)));
        ctx.request_repaint();
    }
    *open = true;
}

/// 描画の前に前パスでの move_to_top の結果だけを一度読む。
pub(crate) fn check_pending(ctx: &egui::Context) {
    let current_frame = ctx.cumulative_frame_nr();
    for id in [
        *VIDEO_UPSCALE_TASKS_ID,
        *AUTO_TAG_PROGRESS_ID,
        *CAPTION_PROGRESS_ID,
        *TRANSCRIPT_PROGRESS_ID,
    ] {
        let command = ctx.data_mut(|data| {
            let key = id.with("reshow_order_check");
            let (command, frame) = data.get_temp::<(&'static str, u64)>(key)?;
            if frame >= current_frame {
                return None;
            }
            data.remove::<(&'static str, u64)>(key);
            Some(command)
        });
        if let Some(command) = command {
            crate::logger::log(format!(
                "modeless re-show result command={command} topmost_middle={} top_middle={:?}",
                visible_top_middle(ctx) == Some(egui::LayerId::new(egui::Order::Middle, id)),
                visible_top_middle(ctx),
            ));
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn pass(ctx: &egui::Context, draw: impl FnMut(&egui::Context)) {
        ctx.run_pass(egui::RawInput::default(), draw)
            .drop_without_applying_deltas();
    }

    #[test]
    fn section1130_reshow_covered_open_window_raises_and_logs_once() {
        for (id, command) in [
            (*VIDEO_UPSCALE_TASKS_ID, "VideoShowUpscaleTasks"),
            (*AUTO_TAG_PROGRESS_ID, "ToolsShowAutoTagProgress"),
            (*CAPTION_PROGRESS_ID, "ToolsShowCaptionProgress"),
            (*TRANSCRIPT_PROGRESS_ID, "ToolsShowTranscriptProgress"),
        ] {
            let ctx = egui::Context::default();
            let cover = egui::Id::unique("section1130_cover");
            let draw = |ctx: &egui::Context| {
                egui::Window::new("progress").id(id).show(ctx, |ui| {
                    ui.label("progress");
                });
                egui::Window::new("cover").id(cover).show(ctx, |ui| {
                    ui.label("cover");
                });
            };
            pass(&ctx, draw);
            pass(&ctx, |ctx| {
                draw(ctx);
                ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, cover));
            });
            assert_eq!(
                visible_top_middle(&ctx),
                Some(egui::LayerId::new(egui::Order::Middle, cover))
            );
            let mut open = true;
            let (_, lines) = crate::logger::capture_for_test(|| {
                pass(&ctx, |ctx| {
                    draw(ctx);
                    show(ctx, &mut open, id, command);
                });
                pass(&ctx, |ctx| {
                    check_pending(ctx);
                    draw(ctx);
                });
                pass(&ctx, |ctx| {
                    check_pending(ctx);
                    draw(ctx);
                });
            });
            assert_eq!(
                visible_top_middle(&ctx),
                Some(egui::LayerId::new(egui::Order::Middle, id))
            );
            assert_eq!(
                lines
                    .iter()
                    .filter(|line| line.contains("modeless re-show command="))
                    .count(),
                1
            );
            assert!(
                lines
                    .iter()
                    .any(|line| line.contains(command) && line.contains("topmost_middle=false"))
            );
            assert_eq!(
                lines
                    .iter()
                    .filter(|line| line.contains("modeless re-show result")
                        && line.contains("topmost_middle=true"))
                    .count(),
                1
            );
        }
    }

    #[test]
    fn section1130_closed_window_only_opens_without_log_or_order_check() {
        let ctx = egui::Context::default();
        for id in [
            *VIDEO_UPSCALE_TASKS_ID,
            *AUTO_TAG_PROGRESS_ID,
            *CAPTION_PROGRESS_ID,
            *TRANSCRIPT_PROGRESS_ID,
        ] {
            let mut open = false;
            let (_, lines) = crate::logger::capture_for_test(|| {
                pass(&ctx, |ctx| show(ctx, &mut open, id, "closed"));
                pass(&ctx, check_pending);
            });
            assert!(open);
            assert!(lines.is_empty());
        }
    }
}
