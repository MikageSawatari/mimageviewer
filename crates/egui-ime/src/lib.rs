//! Shared egui IME, text-focus and clipboard input policy.
//!
//! Install the input policy before the first pass of each Context. Hosts retain
//! their own shortcut ownership, diagnostics and application-wide focus policy.

mod clipboard;
mod tab_focus;

pub use clipboard::{ClipboardCommand, native_windows_clipboard_command, winit_clipboard_command};
pub use tab_focus::{cancel_tab_focus_traversal, install_tab_shortcut_focus_policy};

use std::collections::HashMap;

const IME_FOCUS_RETRY_ID: &str = "miv_ime_focus_retry";
const IME_TEXT_FOCUS_CONTRACT_ID: &str = "miv_ime_text_focus_contract";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ImeFocusState {
    #[default]
    Inactive,
    Composing,
    /// Stop claiming shortcuts, but retain the preedit cancellation obligation
    /// until the IME sends its terminal event (possibly in a later pass).
    UnfocusedComposition,
}

impl ImeFocusState {
    fn composing(self) -> bool {
        self == Self::Composing
    }

    fn lose_focus(&mut self) {
        if self.composing() {
            *self = Self::UnfocusedComposition;
        }
    }

    #[allow(
        deprecated,
        reason = "Enabled/Disabled remain compatibility notifications until producer cancellation has an equivalent contract"
    )]
    fn apply_event(&mut self, event: &egui::Event) {
        match event {
            egui::Event::WindowFocused(false) => self.lose_focus(),
            egui::Event::Ime(ime) => {
                *self = match ime {
                    egui::ImeEvent::Enabled => Self::Composing,
                    egui::ImeEvent::Preedit { text, .. } if !text.is_empty() => Self::Composing,
                    egui::ImeEvent::Preedit { .. }
                    | egui::ImeEvent::Commit(_)
                    | egui::ImeEvent::Disabled => Self::Inactive,
                    // Surrounding-text edits do not terminate the current composition.
                    egui::ImeEvent::DeleteSurrounding { .. } => *self,
                };
            }
            _ => {}
        }
    }
}

/// Pre-`Memory::begin_pass` owner of IME composition state and input repair.
///
/// The host input bridge excludes key presses handled by the IME (winit's
/// `NamedKey::Process`); IME events still arrive here. Windows
/// can finish cancellation with `Disabled` but no empty preedit. In that case
/// this plugin inserts the `Preedit("")` expected by `TextEdit` while its
/// composition selection is still intact. Ordinary key events are preserved.
#[derive(Default)]
struct ImeInputPlugin {
    viewports: HashMap<egui::ViewportId, ImeFocusState>,
}

impl ImeInputPlugin {
    fn retain_viewports(
        &mut self,
        ctx: &egui::Context,
        mut is_live: impl FnMut(egui::ViewportId) -> bool,
    ) {
        self.viewports.retain(|&id, _| {
            if is_live(id) {
                return true;
            }
            forget_viewport_text_focus(ctx, id);
            false
        });
    }

    fn composing_in_viewport(&self, viewport_id: egui::ViewportId) -> bool {
        self.viewports
            .get(&viewport_id)
            .is_some_and(|state| state.composing())
    }
}

impl egui::Plugin for ImeInputPlugin {
    fn debug_name(&self) -> &'static str {
        "miv_ime_input_policy"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        // RawInput lists all live viewports. A destroyed viewport must not leave
        // composition behind when its id is reused without a terminal event.
        self.retain_viewports(ctx, |id| input.viewports.contains_key(&id));
        let state = self.viewports.entry(input.viewport_id).or_default();
        normalize_ime_input(&mut input.events, state);
        if !input.focused {
            state.lose_focus();
        }
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        // Normal viewport GC happens after the input hook. End that owner's
        // input/focus policy now: the same ID can reopen before another UI pass
        // observes its absence, and run_logic does not invoke input hooks.
        // This is the complete post-GC registration set, including hidden and
        // minimized viewports; visibility alone never ends their policy.
        self.retain_viewports(ctx, |id| output.viewport_output.contains_key(&id));
    }
}

/// Install the IME input policy before the first pass of an egui context.
///
/// `Context::add_plugin` is idempotent by plugin type, so test and production
/// setup may safely call this more than once.
pub fn install_ime_input_policy(ctx: &egui::Context) {
    ctx.add_plugin(ImeInputPlugin::default());
}

/// End IME policy ownership for registrations explicitly retired by the backend.
///
/// Pass exactly the IDs returned by [`egui::Context::retire_viewport`], including
/// retired descendants. Call immediately after that operation, outside plugin
/// callbacks and Context/backend locks, before another logic/UI operation or
/// same-ID registration. Unlike normal end-pass GC, explicit retirement runs
/// without input/output hooks, so those hooks cannot end the old owner's policy.
///
/// This removes only those owners' composition, text-focus contracts and focus
/// retries. It does not consume input, reset shared widget data, install a plugin,
/// or infer retirement from hidden/minimized metadata. Empty/already-cleaned
/// lists are harmless; merely hiding/minimizing a live viewport must not call it.
pub fn retire_viewport_ime_policy(ctx: &egui::Context, retired: &[egui::ViewportId]) {
    let _ = ctx.with_plugin(|plugin: &mut ImeInputPlugin| {
        for id in retired {
            plugin.viewports.remove(id);
        }
    });
    for &id in retired {
        forget_viewport_text_focus(ctx, id);
    }
}

#[allow(
    deprecated,
    reason = "Disabled is the Windows cancellation terminal; preserve notification compatibility during the 0.37 migration"
)]
fn normalize_ime_input(events: &mut Vec<egui::Event>, state: &mut ImeFocusState) {
    // Only a *non-empty* commit confirms text. Windows ends a cancelled composition
    // with an empty `Commit("")` (observed sequence on Esc:
    // `Disabled, Disabled, Commit(""), Disabled, Disabled`), and egui's commit handler
    // skips `delete_selected` when the prediction is empty, so the preedit stays in the
    // buffer as if it had been confirmed. Treating that as a real commit would suppress
    // the cancel below, which is exactly the bug this normalizer exists to fix.
    let commit_in_input = events.iter().any(
        |event| matches!(event, egui::Event::Ime(egui::ImeEvent::Commit(text)) if !text.is_empty()),
    );
    let mut normalized = Vec::with_capacity(events.len().saturating_add(1));

    for event in std::mem::take(events) {
        if let egui::Event::Ime(ime) = &event {
            // A composition ends without text either as `Disabled` or as an empty
            // `Commit("")`, depending on the IME. Whichever arrives first is the point
            // where the preedit is still selected, so that is where the cancel belongs.
            let ends_composition_without_text =
                matches!(ime, egui::ImeEvent::Disabled | egui::ImeEvent::Commit(_))
                    && !matches!(ime, egui::ImeEvent::Commit(text) if !text.is_empty());
            if ends_composition_without_text
                && *state != ImeFocusState::Inactive
                && !commit_in_input
            {
                normalized.push(egui::Event::Ime(egui::ImeEvent::Preedit {
                    text: String::new(),
                    active_range_chars: None,
                }));
            }
        }
        state.apply_event(&event);
        normalized.push(event);
    }

    *events = normalized;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
/// Host diagnostic policy recorded with the focus contract; no keys are logged here.
pub enum TextInputDiagnosticKeyPolicy {
    #[default]
    Standard,
    Sensitive,
}

#[derive(Clone, Copy, Debug)]
struct ImeTextFocusContract {
    widget_id: egui::Id,
    focused_pass: u64,
    diagnostic_key_policy: TextInputDiagnosticKeyPolicy,
}

impl Default for ImeTextFocusContract {
    fn default() -> Self {
        Self {
            widget_id: egui::Id::NULL,
            focused_pass: 0,
            diagnostic_key_policy: TextInputDiagnosticKeyPolicy::Standard,
        }
    }
}

fn focus_retry_id(viewport_id: egui::ViewportId, widget_id: egui::Id) -> egui::Id {
    egui::Id::unique((IME_FOCUS_RETRY_ID, viewport_id, widget_id))
}

fn text_focus_contract_id(viewport_id: egui::ViewportId) -> egui::Id {
    egui::Id::unique((IME_TEXT_FOCUS_CONTRACT_ID, viewport_id))
}

fn forget_viewport_text_focus(ctx: &egui::Context, viewport_id: egui::ViewportId) {
    ctx.data_mut(|data| {
        if let Some(contract) =
            data.remove_temp::<ImeTextFocusContract>(text_focus_contract_id(viewport_id))
        {
            data.remove_temp::<u64>(focus_retry_id(viewport_id, contract.widget_id));
        }
    });
}

/// A read-only copy of the helper-managed focus contract for host diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextFocusContractSnapshot {
    pub widget_id: egui::Id,
    pub focused_pass: u64,
    pub diagnostic_key_policy: TextInputDiagnosticKeyPolicy,
}

/// Read the current viewport's contract, including a recently unfocused field.
///
/// The host chooses the allowed pass age. Reading this snapshot neither updates
/// the contract nor starts diagnostics or examines another viewport's events.
pub fn text_focus_contract_snapshot(ctx: &egui::Context) -> Option<TextFocusContractSnapshot> {
    let id = text_focus_contract_id(ctx.viewport_id());
    ctx.data(|data| {
        data.get_temp::<ImeTextFocusContract>(id)
            .map(|contract| TextFocusContractSnapshot {
                widget_id: contract.widget_id,
                focused_pass: contract.focused_pass,
                diagnostic_key_policy: contract.diagnostic_key_policy,
            })
    })
}

/// Return whether the current viewport is composing after this pass's IME events.
///
/// The pre-input plugin owns viewport-local composition state. This function is
/// a read-only projection for App shortcut gates and TextEdit helpers; it does not
/// start host diagnostics or consume input events.
pub fn ime_input_active(ctx: &egui::Context) -> bool {
    let viewport_id = ctx.viewport_id();
    ctx.with_plugin(|plugin: &mut ImeInputPlugin| plugin.composing_in_viewport(viewport_id))
        .unwrap_or(false)
}

/// Whether the current viewport has composition awaiting a terminal IME event.
///
/// Unlike [`ime_input_active`], this remains true after window focus loss, until
/// Commit, empty Preedit or Disabled ends the composition. Search-input waits
/// must not treat unfocused preedit as committed text. This is a read-only
/// projection; shortcut gates continue to use `ime_input_active`.
pub fn ime_composition_unfinished(ctx: &egui::Context) -> bool {
    let viewport_id = ctx.viewport_id();
    ctx.with_plugin(|plugin: &mut ImeInputPlugin| {
        plugin
            .viewports
            .get(&viewport_id)
            .is_some_and(|state| *state != ImeFocusState::Inactive)
    })
    .unwrap_or(false)
}

/// Read IME activity for an explicitly selected viewport without consuming its
/// event queue or changing its composition state.
///
/// The plugin updates this shared state before the selected viewport's pass.
/// Cross-viewport consumers may then inspect the same Context-owned snapshot.
pub fn ime_input_active_in_viewport(ctx: &egui::Context, viewport_id: egui::ViewportId) -> bool {
    ctx.with_plugin(|plugin: &mut ImeInputPlugin| plugin.composing_in_viewport(viewport_id))
        .unwrap_or(false)
}

/// Project unprocessed IME events onto the plugin-owned composition snapshot.
///
/// Native presenter events can be queued before its next egui pass. The queue
/// remains the event owner; this read-only projection avoids a second presenter
/// composition flag while still making pre-render clipboard routing exact.
pub fn ime_composing_with_pending_events(
    ctx: &egui::Context,
    viewport_id: egui::ViewportId,
    pending_events: &[egui::Event],
) -> bool {
    let mut state = ctx
        .with_plugin(|plugin: &mut ImeInputPlugin| {
            plugin
                .viewports
                .get(&viewport_id)
                .copied()
                .unwrap_or_default()
        })
        .unwrap_or_default();
    for event in pending_events {
        state.apply_event(event);
    }
    state.composing()
}

/// Return the helper-managed text input that currently owns egui focus,
/// including a tracked DragValue numeric editor.
///
/// The contract is recorded while the widget is actually drawn. Reading it in
/// the next pass lets input handlers that run before panel drawing distinguish
/// a TextEdit from a focused slider without inspecting feature-specific draft
/// state.
pub fn focused_text_input(ctx: &egui::Context) -> Option<egui::Id> {
    let focused = ctx.memory(|memory| memory.focused())?;
    let pass = ctx.cumulative_pass_nr();
    let id = text_focus_contract_id(ctx.viewport_id());
    ctx.data(|data| {
        data.get_temp::<ImeTextFocusContract>(id)
            .filter(|contract| {
                contract.widget_id == focused && pass.saturating_sub(contract.focused_pass) <= 1
            })
            .map(|contract| contract.widget_id)
    })
}

fn keyboard_focus_recovery_input(ctx: &egui::Context) -> bool {
    ctx.input(|input| {
        let key_pressed = input
            .events
            .iter()
            .any(|event| matches!(event, egui::Event::Key { pressed: true, .. }));
        let pointer_pressed = input.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::PointerButton { pressed: true, .. } | egui::Event::Touch { .. }
            )
        });
        key_pressed && !pointer_pressed
    })
}

fn remember_text_focus(
    ctx: &egui::Context,
    widget_id: egui::Id,
    diagnostic_key_policy: TextInputDiagnosticKeyPolicy,
) {
    let contract = ImeTextFocusContract {
        widget_id,
        focused_pass: ctx.cumulative_pass_nr(),
        diagnostic_key_policy,
    };
    let viewport_id = ctx.viewport_id();
    let id = text_focus_contract_id(viewport_id);
    ctx.data_mut(|data| {
        if let Some(previous) = data.get_temp::<ImeTextFocusContract>(id)
            && previous.widget_id != widget_id
        {
            // A new field supersedes the previous field's recovery claim.
            // Keep every pending retry owned by the known viewport contract,
            // so viewport GC can remove it without clearing shared widget data.
            data.remove_temp::<u64>(focus_retry_id(viewport_id, previous.widget_id));
        }
        data.insert_temp(id, contract);
    });
}

fn forget_text_focus(ctx: &egui::Context, widget_id: egui::Id) {
    let viewport_id = ctx.viewport_id();
    let id = text_focus_contract_id(viewport_id);
    ctx.data_mut(|data| {
        if data
            .get_temp::<ImeTextFocusContract>(id)
            .is_some_and(|contract| contract.widget_id == widget_id)
        {
            data.remove_temp::<ImeTextFocusContract>(id);
            data.remove_temp::<u64>(focus_retry_id(viewport_id, widget_id));
        }
    });
}

/// Record a DragValue's numeric editor in the shared text-input focus contract.
/// Unlike free-text helpers, this never restores focus: Escape belongs to the
/// DragValue's own edit cancellation.
pub fn track_drag_value_focus(response: &egui::Response) {
    let ctx = &response.ctx;
    if response.has_focus() {
        // Numeric settings are not sensitive text. Standard diagnostics already
        // redact character keys and never record the entered value.
        remember_text_focus(ctx, response.id, TextInputDiagnosticKeyPolicy::Standard);
    } else if response.lost_focus() {
        forget_text_focus(ctx, response.id);
    }
}

/// Finish explicit editing without leaving a keyboard-driven recovery claim.
/// Other widgets and viewports keep their own focus contracts.
pub fn end_text_input(ctx: &egui::Context, widget_id: egui::Id) {
    ctx.memory_mut(|memory| memory.surrender_focus(widget_id));
    forget_text_focus(ctx, widget_id);
}

/// Return the helper-managed field whose keyboard-driven focus loss must retain
/// text-input ownership in this pass.
///
/// Ownership is deliberately limited to the pass immediately after the field
/// was observed focused. This covers both IME processing and egui's begin-pass
/// Escape handling, which can clear focus before the fullscreen handler runs.
/// Pointer input and focus already moved to another widget both win.
pub fn recovering_text_input(ctx: &egui::Context) -> Option<egui::Id> {
    if !keyboard_focus_recovery_input(ctx) || ctx.memory(|memory| memory.focused()).is_some() {
        return None;
    }
    let pass = ctx.cumulative_pass_nr();
    let id = text_focus_contract_id(ctx.viewport_id());
    ctx.data(|data| {
        data.get_temp::<ImeTextFocusContract>(id)
            .filter(|contract| pass.saturating_sub(contract.focused_pass) <= 1)
            .map(|contract| contract.widget_id)
    })
}

/// IME 中のキー入力による `TextEdit` の一時的なフォーカス離脱を防止・復帰する。
///
/// `focus_request` は、呼び出し側が初回フォーカス等に使う request latch があれば渡す。
/// helper は呼び出し側の latch を書き換えず、viewport / widget ID ごとの次 pass 限りの
/// retry を所有する。変換終了後の通常 Enter / Escape は focus を手放す。pointer event を
/// 伴う正当なフォーカス移動は復帰しない。IME が処理したキーの press は入力 bridge が
/// 渡さず、アプリ全体の Tab traversal 無効化はホストの別責務である。
/// この helper は通常のカーソル矢印を field 内に保持し、keyboard focus loss を復帰する。
/// `ime_active` は必ず `TextEdit` 構築前にこのモジュールで採取する。egui は focus 遷移と
/// 同じ pass の Ime event を `TextEdit` 内部で queue から除去することがあり、描画後に読むと
/// fullscreen viewport や native overlay を含む全 context で composition 開始を取り逃がすため。
///
fn restore_focus_for_ime_key(
    ctx: &egui::Context,
    response: &egui::Response,
    ime_active: bool,
    focus_request: Option<&mut bool>,
    diagnostic_key_policy: TextInputDiagnosticKeyPolicy,
) -> bool {
    let viewport_id = ctx.viewport_id();
    let retry_id = focus_retry_id(viewport_id, response.id);
    let pass = ctx.cumulative_pass_nr();
    let retry_requested = ctx.data_mut(|data| data.remove_temp::<u64>(retry_id));
    let may_restore = keyboard_focus_recovery_input(ctx)
        && ctx.memory(|memory| memory.focused()).is_none()
        && (ime_active
            || !ctx.input(|input| {
                input.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Key {
                            key: egui::Key::Enter | egui::Key::Escape,
                            pressed: true,
                            ..
                        }
                    )
                })
            }));
    if focus_request.is_some_and(std::mem::take)
        || (retry_requested
            .is_some_and(|requested_pass| requested_pass.checked_add(1) == Some(pass))
            && may_restore)
    {
        acquire_singleline_focus(ctx, response.id);
    }

    let restored = response.lost_focus() && may_restore;
    if restored {
        acquire_singleline_focus(ctx, response.id);
        ctx.data_mut(|data| data.insert_temp(retry_id, pass));
        ctx.request_repaint();
    }

    if ctx.memory(|memory| memory.has_focus(response.id)) || restored {
        lock_singleline_arrows(ctx, response.id);
        remember_text_focus(ctx, response.id, diagnostic_key_policy);
    } else if response.lost_focus() {
        forget_text_focus(ctx, response.id);
    }

    restored
}

/// Materialize an accepted viewport/widget focus reservation before editing.
/// The host owns the reservation; this function stores no pending state.
pub fn activate_reserved_focus(ui: &egui::Ui, id: egui::Id) -> bool {
    let _ = ime_input_active(ui.ctx());
    if !ui.is_enabled() || !ui.input(|input| input.focused) {
        return false;
    }
    acquire_singleline_focus(ui.ctx(), id);
    true
}

fn lock_singleline_arrows(ctx: &egui::Context, id: egui::Id) {
    ctx.memory_mut(|memory| {
        memory.set_focus_lock_filter(
            id,
            egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            },
        );
    });
}

/// Apply an accepted focus request after a helper-managed field's layout is known.
/// Install the arrow filter atomically with focus: set_focus_lock_filter requires
/// focus in the previous pass and cannot lock a release-time acquisition yet.
/// Keep the viewport focus contract and cursor state without a settling pass.
pub fn request_singleline_focus(response: &egui::Response) {
    request_singleline_focus_id(&response.ctx, response.id);
}

/// Reserve focus and text-input ownership before the editor is drawn next pass.
/// The same contract is used for release-time activation of a compound field.
pub fn request_singleline_focus_id(ctx: &egui::Context, id: egui::Id) {
    acquire_singleline_focus(ctx, id);
    remember_text_focus(ctx, id, TextInputDiagnosticKeyPolicy::Standard);
}

fn acquire_singleline_focus(ctx: &egui::Context, id: egui::Id) {
    ctx.memory_mut(|memory| {
        // begin_pass may already have interpreted this editor's arrow as focus
        // navigation. Cancel that move and lock the next pass atomically, even
        // when the field did not own focus at the start of this pass.
        memory.move_focus(egui::FocusDirection::None);
        memory.request_focus_with_filter(
            id,
            egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            },
        );
    });
}

pub fn show_singleline<'text>(
    ui: &mut egui::Ui,
    text: &'text mut dyn egui::TextBuffer,
    focus_request: Option<&mut bool>,
    configure: impl FnOnce(egui::TextEdit<'text>) -> egui::TextEdit<'text>,
) -> egui::widgets::text_edit::TextEditOutput {
    // `TextEdit` は focus 遷移と同じ pass の Ime event を内部で除去することがある。
    // 必ず widget を描く前に、この viewport の event queue を共有 state へ取り込む。
    let ime_active = ime_input_active(ui.ctx());
    let output = configure(egui::TextEdit::singleline(text)).show(ui);
    let _ = restore_focus_for_ime_key(
        ui.ctx(),
        &output.response,
        ime_active,
        focus_request,
        TextInputDiagnosticKeyPolicy::Standard,
    );
    output
}

pub fn add_singleline<'text>(
    ui: &mut egui::Ui,
    text: &'text mut dyn egui::TextBuffer,
    focus_request: Option<&mut bool>,
    configure: impl FnOnce(egui::TextEdit<'text>) -> egui::TextEdit<'text>,
) -> egui::Response {
    add_singleline_with_policy(
        ui,
        text,
        focus_request,
        TextInputDiagnosticKeyPolicy::Standard,
        configure,
    )
}

/// Add a single-line field whose focus contract carries the Sensitive policy.
/// Hosts may read the contract snapshot to redact diagnostic key details while
/// recording their own focus and keyboard-ownership transitions.
pub fn add_singleline_sensitive<'text>(
    ui: &mut egui::Ui,
    text: &'text mut dyn egui::TextBuffer,
    focus_request: Option<&mut bool>,
    configure: impl FnOnce(egui::TextEdit<'text>) -> egui::TextEdit<'text>,
) -> egui::Response {
    add_singleline_with_policy(
        ui,
        text,
        focus_request,
        TextInputDiagnosticKeyPolicy::Sensitive,
        configure,
    )
}

fn add_singleline_with_policy<'text>(
    ui: &mut egui::Ui,
    text: &'text mut dyn egui::TextBuffer,
    focus_request: Option<&mut bool>,
    diagnostic_key_policy: TextInputDiagnosticKeyPolicy,
    configure: impl FnOnce(egui::TextEdit<'text>) -> egui::TextEdit<'text>,
) -> egui::Response {
    let ime_active = ime_input_active(ui.ctx());
    let response = ui.add(configure(egui::TextEdit::singleline(text)));
    let _ = restore_focus_for_ime_key(
        ui.ctx(),
        &response,
        ime_active,
        focus_request,
        diagnostic_key_policy,
    );
    response
}

pub fn add_sized_singleline<'text>(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    text: &'text mut dyn egui::TextBuffer,
    focus_request: Option<&mut bool>,
    configure: impl FnOnce(egui::TextEdit<'text>) -> egui::TextEdit<'text>,
) -> egui::Response {
    let ime_active = ime_input_active(ui.ctx());
    let response = ui.add_sized(size, configure(egui::TextEdit::singleline(text)));
    let _ = restore_focus_for_ime_key(
        ui.ctx(),
        &response,
        ime_active,
        focus_request,
        TextInputDiagnosticKeyPolicy::Standard,
    );
    response
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod explicit_retirement_tests {
    use super::*;

    fn key_event() -> egui::Event {
        egui::Event::Key {
            key: egui::Key::J,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn draw_field(
        ui: &mut egui::Ui,
        id: egui::Id,
        text: &mut String,
        request: Option<&mut bool>,
        lose_focus: bool,
    ) -> egui::Response {
        egui::CentralPanel::default()
            .show(ui, |ui| {
                let ctx = ui.ctx().clone();
                show_singleline(ui, text, request, |edit| {
                    if lose_focus {
                        ctx.memory_mut(|memory| memory.surrender_focus(id));
                    }
                    edit.id(id)
                })
                .response
                .response
            })
            .inner
    }

    #[test]
    fn explicit_text_end_releases_recovery_only_for_the_owning_widget_and_viewport() {
        let ctx = egui::Context::default();
        install_ime_input_policy(&ctx);
        ctx.set_embed_viewports(false);
        let sibling = egui::ViewportId::from_hash_of("text-end-sibling");
        let field = egui::Id::unique("text-end-field");
        let input = |viewport_id| {
            let mut raw = egui::RawInput {
                viewport_id,
                ..Default::default()
            };
            raw.viewports.insert(
                sibling,
                egui::ViewportInfo {
                    parent: Some(egui::ViewportId::ROOT),
                    ..Default::default()
                },
            );
            raw
        };
        for viewport in [sibling, egui::ViewportId::ROOT] {
            ctx.run_ui(input(viewport), |ui| {
                let mut text = String::new();
                let mut focus = true;
                draw_field(ui, field, &mut text, Some(&mut focus), false);
                assert_eq!(focused_text_input(&ctx), Some(field));
                end_text_input(&ctx, field.with("unrelated"));
                assert_eq!(focused_text_input(&ctx), Some(field));
                if viewport == egui::ViewportId::ROOT {
                    end_text_input(&ctx, field);
                    assert!(!ctx.memory(|memory| memory.has_focus(field)));
                    assert!(text_focus_contract_snapshot(&ctx).is_none());
                    let sibling_key = text_focus_contract_id(sibling);
                    assert_eq!(
                        ctx.data(|data| data.get_temp::<ImeTextFocusContract>(sibling_key))
                            .unwrap()
                            .widget_id,
                        field
                    );
                }
            })
            .drop_without_applying_deltas();
        }
        let mut raw = input(egui::ViewportId::ROOT);
        raw.events.push(egui::Event::Key {
            key: egui::Key::ArrowDown,
            physical_key: Some(egui::Key::ArrowDown),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        ctx.run_ui(raw, |_ui| assert!(recovering_text_input(&ctx).is_none()))
            .drop_without_applying_deltas();
    }

    #[test]
    fn explicit_retirement_ends_only_retired_owners_before_logic_and_same_id_reopen() {
        let ctx = egui::Context::default();
        install_ime_input_policy(&ctx);
        ctx.set_embed_viewports(false);
        let target = egui::ViewportId::from_hash_of("retired-ime-target");
        let descendant = egui::ViewportId::from_hash_of("retired-ime-descendant");
        let sibling = egui::ViewportId::from_hash_of("retired-ime-sibling");
        let owners = [target, descendant, sibling];
        // Reuse one widget ID across owners to exercise viewport-scoped retries.
        let field = egui::Id::unique("retired-ime-field");
        let input = |viewport_id, events| {
            let mut input = egui::RawInput {
                viewport_id,
                events,
                ..Default::default()
            };
            for id in owners {
                input.viewports.insert(
                    id,
                    egui::ViewportInfo {
                        parent: Some(if id == descendant {
                            target
                        } else {
                            egui::ViewportId::ROOT
                        }),
                        minimized: Some(true),
                        occluded: Some(true),
                        ..Default::default()
                    },
                );
            }
            input
        };
        let declare = |ctx: &egui::Context, id| {
            ctx.show_viewport_deferred(
                id,
                egui::ViewportBuilder::default().with_visible(false),
                |_, _| {},
            );
        };
        ctx.run_ui(input(egui::ViewportId::ROOT, vec![]), |ui| {
            declare(ui.ctx(), target);
            declare(ui.ctx(), sibling);
        })
        .drop_without_applying_deltas();

        let mut texts = [
            "target".to_owned(),
            "descendant".to_owned(),
            "sibling".to_owned(),
        ];
        for (id, text) in owners.into_iter().zip(&mut texts) {
            let mut request = true;
            ctx.run_ui(input(id, vec![]), |ui| {
                if id == target {
                    declare(ui.ctx(), descendant);
                }
                draw_field(ui, field, text, Some(&mut request), false);
            })
            .drop_without_applying_deltas();
            ctx.run_ui(
                input(
                    id,
                    vec![
                        egui::Event::Ime(egui::ImeEvent::Preedit {
                            text: "変換".into(),
                            active_range_chars: None,
                        }),
                        key_event(),
                    ],
                ),
                |ui| {
                    if id == target {
                        declare(ui.ctx(), descendant);
                    }
                    assert!(draw_field(ui, field, text, None, true).has_focus());
                },
            )
            .drop_without_applying_deltas();
        }
        let snapshot = |id| {
            ctx.data(|data| {
                let contract = data
                    .get_temp::<ImeTextFocusContract>(text_focus_contract_id(id))
                    .unwrap();
                (
                    contract.widget_id,
                    contract.focused_pass,
                    data.get_temp::<u64>(focus_retry_id(id, field)).unwrap(),
                )
            })
        };
        let sibling_before = snapshot(sibling);
        let sibling_input_before = ctx.input_for(sibling, |input| input.events.clone());
        let target_retry = snapshot(target).2;
        // All owners are hidden/minimized yet still live. Neither an empty
        // retirement notification nor logic-only metadata updates may prune them.
        retire_viewport_ime_policy(&ctx, &[]);
        let _ = ctx.run_logic(&input(egui::ViewportId::ROOT, vec![]), |ctx| {
            for id in owners {
                assert!(ime_input_active_in_viewport(ctx, id));
            }
        });

        let retired = ctx.retire_viewport(target);
        assert_eq!(retired.len(), 2);
        assert!(retired.contains(&target));
        assert!(retired.contains(&descendant));
        retire_viewport_ime_policy(&ctx, &retired);
        for id in [target, descendant] {
            assert!(!ime_input_active_in_viewport(&ctx, id));
            ctx.data(|data| {
                assert!(
                    data.get_temp::<ImeTextFocusContract>(text_focus_contract_id(id))
                        .is_none()
                );
                assert!(data.get_temp::<u64>(focus_retry_id(id, field)).is_none());
            });
        }
        assert!(ime_input_active_in_viewport(&ctx, sibling));
        assert_eq!(snapshot(sibling), sibling_before);
        assert_eq!(
            ctx.input_for(sibling, |input| input.events.clone()),
            sibling_input_before
        );
        // An unknown/already retired Context ID yields no cleanup targets.
        let retired_again = ctx.retire_viewport(target);
        assert!(retired_again.is_empty());
        retire_viewport_ime_policy(&ctx, &retired_again);
        assert_eq!(snapshot(sibling), sibling_before);

        // Reopen from logic with no intervening UI pass. Stale native metadata
        // intentionally still contains both retired IDs, so hooks cannot detect
        // the previous owner's absence and repair this later.
        let _ = ctx.run_logic(&input(egui::ViewportId::ROOT, vec![]), |ctx| {
            assert!(!ime_input_active_in_viewport(ctx, target));
            assert!(ime_input_active_in_viewport(ctx, sibling));
            declare(ctx, target);
        });
        for _ in 0..=target_retry {
            ctx.run_ui(input(target, vec![]), |_| {})
                .drop_without_applying_deltas();
        }
        let mut reopened = "reopened".to_owned();
        ctx.run_ui(input(target, vec![key_event()]), |ui| {
            assert!(!ime_input_active(ui.ctx()));
            assert!(text_focus_contract_snapshot(ui.ctx()).is_none());
            assert!(recovering_text_input(ui.ctx()).is_none());
            assert!(!draw_field(ui, field, &mut reopened, None, false).has_focus());
        })
        .drop_without_applying_deltas();
        assert_eq!(reopened, "reopened");
        assert_eq!(snapshot(sibling), sibling_before);
        assert!(ime_input_active_in_viewport(&ctx, sibling));

        let sibling_events = vec![
            egui::Event::Ime(egui::ImeEvent::Commit("確定".into())),
            egui::Event::Text("!".into()),
        ];
        ctx.run_ui(input(sibling, sibling_events.clone()), |ui| {
            assert_eq!(ui.ctx().input(|input| input.events.clone()), sibling_events);
            assert!(!ime_input_active(ui.ctx()));
            assert!(draw_field(ui, field, &mut texts[2], None, false).has_focus());
        })
        .drop_without_applying_deltas();
        assert!(texts[2].contains("確定"));
        assert!(texts[2].ends_with('!'));
    }

    #[test]
    fn explicit_retirement_cleans_focus_contract_without_installing_input_plugin() {
        let ctx = egui::Context::default();
        let target = egui::ViewportId::from_hash_of("uninstalled-retired-ime-target");
        let sibling = egui::ViewportId::from_hash_of("uninstalled-retired-ime-sibling");
        let field = egui::Id::unique("uninstalled-retired-ime-field");
        ctx.data_mut(|data| {
            for id in [target, sibling] {
                data.insert_temp(
                    text_focus_contract_id(id),
                    ImeTextFocusContract {
                        widget_id: field,
                        ..Default::default()
                    },
                );
                data.insert_temp(focus_retry_id(id, field), 1_u64);
            }
        });
        retire_viewport_ime_policy(&ctx, &[target]);
        assert!(ctx.with_plugin(|_: &mut ImeInputPlugin| ()).is_none());
        ctx.data(|data| {
            assert!(
                data.get_temp::<ImeTextFocusContract>(text_focus_contract_id(target))
                    .is_none()
            );
            assert!(
                data.get_temp::<u64>(focus_retry_id(target, field))
                    .is_none()
            );
            assert!(
                data.get_temp::<ImeTextFocusContract>(text_focus_contract_id(sibling))
                    .is_some()
            );
            assert_eq!(
                data.get_temp::<u64>(focus_retry_id(sibling, field)),
                Some(1)
            );
        });
    }
}
