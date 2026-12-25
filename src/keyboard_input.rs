//! Pass-scoped keyboard ownership.
//!
//! The decision itself is deliberately pure. `App` is responsible for taking one
//! [`KeyboardOwnershipSnapshot`] from egui and application state per viewport pass,
//! then caching the selected owner for the existing keymap paths.

/// The phase in which a text input owns the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextInputPhase {
    /// `request_focus` was issued, but egui has not focused the widget yet.
    PendingFocus,
    /// The text widget has keyboard focus.
    Focused,
    /// A helper-managed field owned focus in the previous pass and begin-pass
    /// key processing caused a transient keyboard-driven focus loss here.
    FocusRecovery,
    /// The viewport is composing, even without a focused text field.
    ImeComposing,
}

/// The single text-input claim considered by the pass owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextInputClaim {
    pub widget_id: egui::Id,
    pub phase: TextInputPhase,
}

impl TextInputClaim {
    pub const fn new(widget_id: egui::Id, phase: TextInputPhase) -> Self {
        Self { widget_id, phase }
    }
}

/// The application surface whose shortcuts are eligible in this viewport pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutSurface {
    Main,
    Fullscreen,
}

/// Scope carried by an application-shortcut owner and its future permit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortcutScope {
    pub viewport: egui::ViewportId,
    pub surface: ShortcutSurface,
}

impl ShortcutScope {
    pub const fn new(viewport: egui::ViewportId, surface: ShortcutSurface) -> Self {
        Self { viewport, surface }
    }
}

/// The single keyboard owner selected for one viewport pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyboardOwner {
    Modal,
    /// A Section 1.999 breadcrumb/history menu owns ROOT's main-grid input.
    /// Other main popups and viewer surfaces retain their existing policies.
    MainPopup {
        viewport: egui::ViewportId,
    },
    TextInput {
        viewport: egui::ViewportId,
        widget_id: egui::Id,
        phase: TextInputPhase,
    },
    FocusedUi {
        viewport: egui::ViewportId,
        widget_id: egui::Id,
    },
    ApplicationShortcut {
        scope: ShortcutScope,
    },
    Unclaimed,
}

/// Proof that the pass owner permits application shortcuts.
///
/// The field is private and there is no public constructor. The only issuance
/// path is [`KeyboardOwner::shortcut_permit`], and it succeeds only for
/// [`KeyboardOwner::ApplicationShortcut`]. S4 will make consume APIs require it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortcutPermit {
    scope: ShortcutScope,
}

impl ShortcutPermit {
    pub const fn scope(self) -> ShortcutScope {
        self.scope
    }
}

/// A focused text owner may explicitly yield a history-navigation chord.
/// The App restricts issuance requests to its Local search input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TextInputHistoryPermit {
    viewport: egui::ViewportId,
    widget_id: egui::Id,
}

impl TextInputHistoryPermit {
    pub(crate) fn allows(self, ctx: &egui::Context) -> bool {
        self.viewport == ctx.viewport_id()
            && text_input_history_permit(ctx, self.widget_id) == Some(self)
    }
}

pub(crate) fn text_input_history_permit(
    ctx: &egui::Context,
    widget_id: egui::Id,
) -> Option<TextInputHistoryPermit> {
    match cached_keyboard_owner(ctx)? {
        KeyboardOwner::TextInput {
            viewport,
            widget_id: owner_widget,
            phase:
                TextInputPhase::Focused | TextInputPhase::PendingFocus | TextInputPhase::FocusRecovery,
        } if viewport == ctx.viewport_id() && owner_widget == widget_id => {
            Some(TextInputHistoryPermit {
                viewport,
                widget_id,
            })
        }
        _ => None,
    }
}

/// Proof that the fullscreen fixed-key router may consume a raw egui key.
///
/// This is intentionally separate from [`ShortcutPermit`]. A focused non-text
/// widget must keep allowing fixed fullscreen navigation (for example, an
/// adjustment slider must not steal page arrows), while every text-input phase
/// must retain the raw event for the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FullscreenRawKeyPermit {
    viewport: egui::ViewportId,
}

impl FullscreenRawKeyPermit {
    pub(crate) fn allows(self, ctx: &egui::Context) -> bool {
        self.viewport == ctx.viewport_id()
    }
}

/// Proof that edit history may use the legacy keymap route or the additional
/// non-text widget exception. Each caller retains its outer modal/input gates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EditHistoryKeyPermit {
    viewport: egui::ViewportId,
}

impl EditHistoryKeyPermit {
    pub(crate) fn allows(self, ctx: &egui::Context) -> bool {
        self.viewport == ctx.viewport_id()
    }
}

/// Memory retains popups before they draw; the pass also tracks newly drawn
/// popups (including ones without a Memory open flag).
pub(crate) fn popup_owns_keyboard(ctx: &egui::Context) -> bool {
    egui::Popup::is_any_open(ctx) || ctx.any_popup_open()
}

#[derive(Clone)]
struct PassInputOwners {
    pass: u64,
    popups: egui::ViewportIdMap<egui::Id>,
    text_inputs: egui::ViewportIdMap<egui::Id>,
}

fn pass_input_owners_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique(("pass_input_owners", viewport))
}

struct PassInputOwnershipPolicy;

impl egui::Plugin for PassInputOwnershipPolicy {
    fn debug_name(&self) -> &'static str {
        "miv_pass_input_ownership"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        // The input hook runs before Memory switches to the incoming viewport.
        // Snapshot popup and text owners in every reported viewport before
        // widgets process input. ROOT may handle a key for a child before that child starts its
        // next pass; its previous pass's snapshot is already expired then.
        let viewport = input.viewport_id;
        let popups = input
            .viewports
            .keys()
            .copied()
            .chain(std::iter::once(viewport))
            .filter_map(|id| egui::Popup::current_open_id_for(ctx, id).map(|popup| (id, popup)))
            .collect();
        // Capture focus before begin_pass releases it for Escape. Read Memory
        // outside TextEditState::load: both acquire the Context lock.
        let text_inputs = input
            .viewports
            .keys()
            .copied()
            .chain(std::iter::once(viewport))
            .filter_map(|viewport| {
                let focused = ctx.memory(|memory| memory.focused_in(viewport))?;
                egui::text_edit::TextEditState::load(ctx, focused).map(|_| (viewport, focused))
            })
            .collect();
        let snapshot = PassInputOwners {
            pass: ctx.cumulative_pass_nr_for(viewport),
            popups,
            text_inputs,
        };
        ctx.data_mut(|data| data.insert_temp(pass_input_owners_id(viewport), snapshot));
    }
}

pub(crate) fn install_pass_input_ownership_policy(ctx: &egui::Context) {
    ctx.add_plugin(PassInputOwnershipPolicy);
}

/// The viewport-local Memory popup before widgets process this pass's input.
/// Shared by Escape and wheel ownership; never replace with a live query.
pub(crate) fn popup_at_pass_start(ctx: &egui::Context) -> Option<egui::Id> {
    retained_escape_popup_for(ctx, ctx.viewport_id())
}

/// The focused text editor in this viewport before begin_pass processes keys.
/// Like popup_at_pass_start, this record expires with the receiving pass.
pub(crate) fn text_input_at_pass_start(ctx: &egui::Context) -> Option<egui::Id> {
    let viewport = ctx.viewport_id();
    let pass = ctx.cumulative_pass_nr();
    let id = pass_input_owners_id(viewport);
    ctx.data(|data| {
        data.get_temp::<PassInputOwners>(id)
            .filter(|snapshot| snapshot.pass == pass)
            .and_then(|snapshot| snapshot.text_inputs.get(&viewport).copied())
    })
}

fn retained_escape_popup_for(ctx: &egui::Context, viewport: egui::ViewportId) -> Option<egui::Id> {
    let pass = ctx.cumulative_pass_nr();
    let id = pass_input_owners_id(ctx.viewport_id());
    ctx.data(|data| {
        data.get_temp::<PassInputOwners>(id)
            .filter(|snapshot| snapshot.pass == pass)
            .and_then(|snapshot| snapshot.popups.get(&viewport).copied())
    })
}

/// Both parents and menus read the same pre-input snapshot. No live Memory or
/// pass-local popup query is allowed here: a fresh open+close must keep its Esc
/// for the parent. Production installs the policy alongside IME before pass 0;
/// an uninstalled context has no retained Escape owner.
pub(crate) fn app_escape_allowed(ctx: &egui::Context) -> bool {
    popup_at_pass_start(ctx).is_none()
}

pub(crate) fn popup_owned_escape_at_pass_start(ctx: &egui::Context, popup_id: egui::Id) -> bool {
    popup_at_pass_start(ctx) == Some(popup_id)
}

/// Read the display viewport's popup from the receiving pass's pre-input
/// snapshot. Never use the child's expired previous pass or live popup memory.
pub(crate) fn popup_owned_escape_at_pass_start_for(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    popup_id: egui::Id,
) -> bool {
    retained_escape_popup_for(ctx, viewport) == Some(popup_id)
}

/// The menu receives the egui copy; native-only deliveries use the same local
/// close action. IME owns its Escape and must retain both copies.
pub(crate) fn popup_escape_pressed(ctx: &egui::Context) -> bool {
    popup_escape_pressed_with_repeat(ctx, true)
}

/// Shares popup Escape's modifier policy (any modifiers) with repeat filtering.
pub(crate) fn popup_escape_pressed_with_repeat(ctx: &egui::Context, allow_repeat: bool) -> bool {
    if crate::ime_focus::ime_input_active(ctx) {
        return false;
    }
    if ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(event, egui::Event::Key { key: egui::Key::Escape, pressed: true, repeat, .. }
            if allow_repeat || !*repeat)
        })
    }) {
        return true;
    }
    #[cfg(windows)]
    return crate::key_input::pressed_key_down(ctx.viewport_id(), |edge| {
        edge.virtual_key == 0x1B && (allow_repeat || !edge.repeat)
    });
    #[cfg(not(windows))]
    false
}

/// A local modal/history/menu action claims the same delivery in both input systems.
/// History accepts plain chords; egui context-menu dismissal accepts any Esc.
pub(crate) fn claim_local_key(ctx: &egui::Context, key: egui::Key, plain_only: bool) {
    ctx.input_mut(|input| {
        input.events.retain(|event| {
            !matches!(event, egui::Event::Key { key: pressed, pressed: true, modifiers, .. }
                if *pressed == key && (!plain_only || modifiers.is_none()))
        });
    });
    #[cfg(windows)]
    {
        let Some(key_name) = crate::keymap::KeyName::from_egui(key) else {
            return;
        };
        let virtual_key = key_name.to_vk();
        crate::key_input::consume_key_edges(ctx.viewport_id(), |edge| {
            edge.virtual_key == virtual_key
                && (!plain_only || (!edge.ctrl && !edge.shift && !edge.alt))
        });
    }
}

pub(crate) fn claim_history_key(ctx: &egui::Context, key: egui::Key) {
    claim_local_key(ctx, key, true);
}

pub(crate) fn claim_popup_escape(ctx: &egui::Context) {
    claim_local_key(ctx, egui::Key::Escape, false);
}

/// Why a viewport pass may dispatch discrete keyboard input.
///
/// Focus is only one possible proof. On Windows a key edge already stamped
/// with this viewport is event-time evidence that must survive a later focus
/// loss in the same egui frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiscreteKeyInputSource {
    FocusedViewport,
    RoutedKeyEdge,
}

/// Proof that discrete keyboard input belongs to this viewport pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DiscreteKeyInputPermit {
    viewport: egui::ViewportId,
    source: DiscreteKeyInputSource,
}

impl DiscreteKeyInputPermit {
    #[cfg(test)]
    pub(crate) const fn source(self) -> DiscreteKeyInputSource {
        self.source
    }
}

/// Proof that current keyboard level may be sampled for this viewport.
///
/// Unlike a discrete edge, `GetAsyncKeyState` and egui key/modifier levels are
/// process-global or frame-final observations. They are valid only while the
/// owning viewport still has focus. The private fields keep low-level OS
/// helpers from manufacturing this proof themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FocusedKeyStatePermit {
    viewport: egui::ViewportId,
}

impl FocusedKeyStatePermit {
    pub(crate) const fn viewport(self) -> egui::ViewportId {
        self.viewport
    }

    pub(crate) fn allows(self, ctx: &egui::Context) -> bool {
        self.viewport == ctx.viewport_id()
    }
}

/// Pass-local keyboard evidence. This is derived state, never stored on App.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct KeyboardInputPermits {
    pub(crate) discrete: Option<DiscreteKeyInputPermit>,
    pub(crate) current_level: Option<FocusedKeyStatePermit>,
}

pub(crate) const fn decide_keyboard_input_permits(
    viewport: egui::ViewportId,
    viewport_focused: bool,
    routed_key_down: bool,
) -> KeyboardInputPermits {
    let current_level = if viewport_focused {
        Some(FocusedKeyStatePermit { viewport })
    } else {
        None
    };
    let discrete = if viewport_focused {
        Some(DiscreteKeyInputPermit {
            viewport,
            source: DiscreteKeyInputSource::FocusedViewport,
        })
    } else if routed_key_down {
        Some(DiscreteKeyInputPermit {
            viewport,
            source: DiscreteKeyInputSource::RoutedKeyEdge,
        })
    } else {
        None
    };
    KeyboardInputPermits {
        discrete,
        current_level,
    }
}

/// Collect pass-local input evidence for the current viewport.
pub(crate) fn keyboard_input_permits(ctx: &egui::Context) -> KeyboardInputPermits {
    let viewport = ctx.viewport_id();
    let viewport_focused = ctx.input(|input| input.viewport().focused).unwrap_or(true);
    #[cfg(windows)]
    let routed_key_down = crate::key_input::frame_had_key_down(viewport);
    #[cfg(not(windows))]
    let routed_key_down = false;
    decide_keyboard_input_permits(viewport, viewport_focused, routed_key_down)
}

/// Main's WH_GETMESSAGE hook drain decision after its existing session and
/// foreground exclusions. Routed key edges use a separate discrete permit;
/// this current-focus decision must never replace that event-time evidence.
pub(crate) const fn main_keyboard_drains_mouse_nav(
    detached: bool,
    main_focused: bool,
    native_video: bool,
) -> bool {
    !detached || main_focused || native_video
}

/// Semantic events are independent of the keymap's physical press route.
pub(crate) fn clipboard_semantic_requests(events: &[egui::Event]) -> (bool, bool) {
    let mut copy = false;
    let mut cut = false;
    for event in events {
        match event {
            egui::Event::Copy => copy = true,
            egui::Event::Cut => cut = true,
            _ => {}
        }
    }
    (copy, cut)
}

/// Finish a field's accepted Enter before its focus is released to grid navigation.
///
/// The text owner covers this viewport's native deliveries for the backend frame,
/// including characters/clipboard/native-only keys preceding Enter. egui does not
/// replay its RawInput events on layout retries, but native edges otherwise remain.
/// A button submission without that text owner only claims Enter. Sibling viewports
/// and the next backend frame keep their own deliveries.
pub(crate) fn claim_text_input_submit(ctx: &egui::Context, widget_id: egui::Id) {
    #[cfg(windows)]
    {
        let owns_text_batch = matches!(cached_keyboard_owner(ctx), Some(KeyboardOwner::TextInput {
            viewport,
            phase: TextInputPhase::Focused | TextInputPhase::FocusRecovery | TextInputPhase::PendingFocus,
            ..
        }) if viewport == ctx.viewport_id());
        crate::key_input::consume_key_edges(ctx.viewport_id(), |edge| {
            owns_text_batch || edge.virtual_key == 0x0D
        });
    }
    ctx.input_mut(|input| {
        input.events.retain(|event| {
            !matches!(
                event,
                egui::Event::Key {
                    key: egui::Key::Enter,
                    ..
                }
            )
        });
    });
    crate::ime_focus::end_text_input(ctx, widget_id);
}

/// Capture the submit owner before drawing a field. `lost_focus` alone includes
/// two passes of egui history and can therefore name a different, stale field.
pub(crate) fn text_input_owns_submit(ctx: &egui::Context, widget_id: egui::Id) -> bool {
    if crate::ime_focus::ime_input_active(ctx)
        || cached_keyboard_owner(ctx).is_some_and(KeyboardOwner::blocks_main_shortcut_phase)
    {
        return false;
    }
    match ctx.memory(|memory| memory.focused()) {
        Some(focused) => focused == widget_id,
        None => {
            crate::ime_focus::recovering_text_input(ctx) == Some(widget_id)
                || matches!(cached_keyboard_owner(ctx), Some(KeyboardOwner::TextInput {
                viewport, widget_id: owner, phase: TextInputPhase::PendingFocus,
            }) if viewport == ctx.viewport_id() && owner == widget_id && crate::ui_history_field::is_open_for(ctx, widget_id))
        }
    }
}

pub(crate) fn focused_key_state_permit(ctx: &egui::Context) -> Option<FocusedKeyStatePermit> {
    focused_key_state_permit_for_viewport(
        ctx.viewport_id(),
        ctx.input(|input| input.viewport().focused).unwrap_or(true),
    )
}

/// Issue a current-level permit for an explicitly observed viewport.
///
/// This is used when rendering from another egui context (for example the
/// fullscreen state prepared from ROOT). The caller remains responsible for
/// supplying the owning viewport's focus observation.
pub(crate) const fn focused_key_state_permit_for_viewport(
    viewport: egui::ViewportId,
    viewport_focused: bool,
) -> Option<FocusedKeyStatePermit> {
    if viewport_focused {
        Some(FocusedKeyStatePermit { viewport })
    } else {
        None
    }
}

impl KeyboardOwner {
    /// Text-input branches remain individually admitted in the main shortcut
    /// phase; dialogs and the main popup owner reject the entire phase.
    pub(crate) const fn blocks_main_shortcut_phase(self) -> bool {
        matches!(self, Self::Modal | Self::MainPopup { .. })
    }

    pub(crate) const fn edit_history_key_permit(
        self,
        viewport: egui::ViewportId,
        popup_open: bool,
        text_edit_focused: bool,
    ) -> Option<EditHistoryKeyPermit> {
        // TextEdit always owns its history, even when a modeless VST3 panel
        // makes the ROOT owner Modal before text claims are considered.
        // DragValue's internal TextEdit (including retained state) counts too.
        if text_edit_focused {
            return None;
        }
        // Apart from text editing, preserve the legacy keymap's allowed set.
        // Modal/Unclaimed have no viewport payload: their caller supplies the
        // current viewport and still owns the outer modal/discrete-input gate.
        let viewport = match self {
            Self::ApplicationShortcut { scope } => scope.viewport,
            Self::TextInput { viewport, .. }
            | Self::FocusedUi { viewport, .. }
            | Self::MainPopup { viewport } => viewport,
            Self::Modal | Self::Unclaimed => viewport,
        };
        if !self.blocks_legacy_keymap_shortcuts() {
            return Some(EditHistoryKeyPermit { viewport });
        }
        match self {
            // DragValue renders its internal TextEdit whenever an enabled
            // widget has keyboard focus. Its persisted TextEditState also
            // protects numeric editors absent from the helper text claim.
            // A retained state is intentionally treated conservatively.
            Self::FocusedUi { .. } if !popup_open => Some(EditHistoryKeyPermit { viewport }),
            _ => None,
        }
    }

    pub const fn shortcut_permit(self) -> Option<ShortcutPermit> {
        match self {
            Self::ApplicationShortcut { scope } => Some(ShortcutPermit { scope }),
            Self::Modal
            | Self::MainPopup { .. }
            | Self::TextInput { .. }
            | Self::FocusedUi { .. }
            | Self::Unclaimed => None,
        }
    }

    pub(crate) const fn fullscreen_raw_key_permit(self) -> Option<FullscreenRawKeyPermit> {
        match self {
            Self::ApplicationShortcut { scope }
                if matches!(scope.surface, ShortcutSurface::Fullscreen) =>
            {
                Some(FullscreenRawKeyPermit {
                    viewport: scope.viewport,
                })
            }
            // Fixed Esc/arrows deliberately pass through non-text widget focus:
            // sliders and similar controls must not take fullscreen navigation.
            Self::FocusedUi { viewport, .. } => Some(FullscreenRawKeyPermit { viewport }),
            Self::Modal
            | Self::MainPopup { .. }
            | Self::TextInput { .. }
            | Self::ApplicationShortcut { .. }
            | Self::Unclaimed => None,
        }
    }

    /// S3 compatibility projection for `App::shortcuts_blocked_by_text_input`.
    ///
    /// Pending focus is intentionally not activated as a new behavior in S3.
    /// S4 will switch callers from this legacy projection to `ShortcutPermit`.
    pub(crate) const fn blocks_legacy_main_shortcuts(self) -> bool {
        match self {
            Self::Modal | Self::MainPopup { .. } => true,
            Self::TextInput {
                phase:
                    TextInputPhase::Focused
                    | TextInputPhase::FocusRecovery
                    | TextInputPhase::ImeComposing,
                ..
            } => true,
            Self::ApplicationShortcut { scope } => {
                matches!(scope.surface, ShortcutSurface::Fullscreen)
            }
            Self::TextInput {
                phase: TextInputPhase::PendingFocus,
                ..
            }
            | Self::FocusedUi { .. }
            | Self::Unclaimed => false,
        }
    }

    /// S3 compatibility projection for the S1 `wants_keyboard_input` checks.
    ///
    /// Focused and IME text owners also block here because they can outrank the
    /// generic focused-UI claim that came from `Context::wants_keyboard_input`.
    /// Pending focus is not activated until S4. Modal and App-tracked states
    /// retain their existing outer gates in S3. Missing pass ownership is
    /// handled separately as fail-closed by `keymap_owner_blocks_shortcuts`.
    pub(crate) const fn blocks_legacy_keymap_shortcuts(self) -> bool {
        matches!(
            self,
            Self::MainPopup { .. }
                | Self::TextInput {
                    phase: TextInputPhase::Focused
                        | TextInputPhase::FocusRecovery
                        | TextInputPhase::ImeComposing,
                    ..
                }
                | Self::FocusedUi { .. }
        )
    }
}

/// Fixed Escape keeps egui's logical matching: extra Shift/Alt are accepted,
/// while Ctrl/Command remain outside this reservation.
pub(crate) fn fixed_escape_modifiers_match(modifiers: egui::Modifiers) -> bool {
    modifiers.matches_logically(egui::Modifiers::NONE)
}

/// The fixed close/cancel action owns both copies of a consumed Escape press.
/// The caller retains its existing modal/IME/keyboard-owner admission checks.
pub(crate) fn consume_fixed_escape(ctx: &egui::Context, viewport: egui::ViewportId) -> bool {
    let consumed = ctx.input_mut_for(viewport, |input| {
        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
    });
    if consumed {
        #[cfg(windows)]
        crate::key_input::consume_key_edges(viewport, |edge| {
            edge.pressed
                && edge.virtual_key == 0x1B
                && fixed_escape_modifiers_match(egui::Modifiers {
                    ctrl: edge.ctrl,
                    shift: edge.shift,
                    alt: edge.alt,
                    command: edge.ctrl,
                    ..Default::default()
                })
        });
    }
    consumed
}

/// Consume a fixed fullscreen key only after the pass owner issued a permit.
pub(crate) fn consume_fullscreen_raw_key(
    ctx: &egui::Context,
    permit: FullscreenRawKeyPermit,
    modifiers: egui::Modifiers,
    key: egui::Key,
) -> bool {
    if !permit.allows(ctx) {
        return false;
    }
    if key == egui::Key::Escape && modifiers == egui::Modifiers::NONE {
        return consume_fixed_escape(ctx, permit.viewport);
    }
    ctx.input_mut(|input| input.consume_key(modifiers, key))
}

/// Pure inputs used to decide a viewport pass's keyboard owner.
///
/// This contains only values copied from application/egui state. In
/// particular, it deliberately has no draft/session field such as
/// `BookBookmarkTitleEdit`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyboardOwnershipSnapshot {
    pub viewport: egui::ViewportId,
    pub viewport_focused: bool,
    pub modal: bool,
    /// A copied Section 1.999 ownership observation, not any egui popup.
    /// Only ROOT/Main interprets it; other surfaces keep their popup policies.
    pub breadcrumb_popup_open: bool,
    pub text_input: Option<TextInputClaim>,
    pub focused_ui: Option<egui::Id>,
    pub shortcut_scope: Option<ShortcutScope>,
}

/// Decide the one keyboard owner for a viewport pass without reading egui or
/// application state.
pub const fn decide_keyboard_owner(snapshot: KeyboardOwnershipSnapshot) -> KeyboardOwner {
    if snapshot.modal {
        return KeyboardOwner::Modal;
    }
    // A field's own submit/IME contract outranks background shortcut blocking.
    if let Some(claim) = snapshot.text_input {
        return KeyboardOwner::TextInput {
            viewport: snapshot.viewport,
            widget_id: claim.widget_id,
            phase: claim.phase,
        };
    }
    if snapshot.breadcrumb_popup_open
        && let Some(scope) = snapshot.shortcut_scope
        && matches!(scope.surface, ShortcutSurface::Main)
        && matches!(scope.viewport, egui::ViewportId::ROOT)
        && matches!(snapshot.viewport, egui::ViewportId::ROOT)
    {
        return KeyboardOwner::MainPopup {
            viewport: snapshot.viewport,
        };
    }
    if let Some(widget_id) = snapshot.focused_ui {
        return KeyboardOwner::FocusedUi {
            viewport: snapshot.viewport,
            widget_id,
        };
    }
    if let Some(scope) = snapshot.shortcut_scope {
        if snapshot.viewport_focused || matches!(scope.surface, ShortcutSurface::Fullscreen) {
            return KeyboardOwner::ApplicationShortcut { scope };
        }
    }
    KeyboardOwner::Unclaimed
}

/// One explicit focus request awaiting egui focus ownership.
///
/// This is the only pending-focus state stored by `App`; no per-widget bools or
/// draft-state sentinels participate in keyboard ownership.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PendingTextInputFocusClaim {
    pub(crate) viewport: egui::ViewportId,
    pub(crate) widget_id: egui::Id,
    pub(crate) issued_pass: u64,
}

impl PendingTextInputFocusClaim {
    pub(crate) const fn new(
        viewport: egui::ViewportId,
        widget_id: egui::Id,
        issued_pass: u64,
    ) -> Self {
        Self {
            viewport,
            widget_id,
            issued_pass,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PendingFocusEvent {
    ObservePass {
        viewport: egui::ViewportId,
        pass: u64,
        focused_widget: Option<egui::Id>,
    },
    EditingEnded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PendingFocusTransition {
    pub(crate) claim: Option<PendingTextInputFocusClaim>,
    pub(crate) ownership: Option<(egui::ViewportId, egui::Id, TextInputPhase)>,
}

/// Advance a pending focus claim without reading egui.
///
/// A claim is released when the target receives focus, another widget receives
/// focus, editing ends explicitly, or the one protected pass finishes without
/// focus. Passes from another viewport neither claim ownership nor age it.
pub(crate) fn transition_pending_focus_claim(
    claim: Option<PendingTextInputFocusClaim>,
    event: PendingFocusEvent,
) -> PendingFocusTransition {
    let Some(claim) = claim else {
        return PendingFocusTransition {
            claim: None,
            ownership: None,
        };
    };
    let PendingFocusEvent::ObservePass {
        viewport,
        pass,
        focused_widget,
    } = event
    else {
        return PendingFocusTransition {
            claim: None,
            ownership: None,
        };
    };
    if viewport != claim.viewport {
        return PendingFocusTransition {
            claim: Some(claim),
            ownership: None,
        };
    }
    if let Some(focused_widget) = focused_widget {
        if focused_widget == claim.widget_id {
            return PendingFocusTransition {
                claim: None,
                ownership: Some((claim.viewport, claim.widget_id, TextInputPhase::Focused)),
            };
        }
        return PendingFocusTransition {
            claim: None,
            ownership: None,
        };
    }
    if pass < claim.issued_pass || pass > claim.issued_pass.saturating_add(1) {
        return PendingFocusTransition {
            claim: None,
            ownership: None,
        };
    }
    PendingFocusTransition {
        claim: Some(claim),
        ownership: Some((
            claim.viewport,
            claim.widget_id,
            TextInputPhase::PendingFocus,
        )),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CachedKeyboardOwner {
    pass: u64,
    owner: KeyboardOwner,
}

fn owner_cache_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique(("keyboard_owner_for_pass", viewport))
}

pub(crate) fn cached_keyboard_owner(ctx: &egui::Context) -> Option<KeyboardOwner> {
    let viewport = ctx.viewport_id();
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|data| {
        data.get_temp::<CachedKeyboardOwner>(owner_cache_id(viewport))
            .filter(|cached| cached.pass == pass)
            .map(|cached| cached.owner)
    })
}

pub(crate) fn cache_keyboard_owner(ctx: &egui::Context, owner: KeyboardOwner) {
    let viewport = ctx.viewport_id();
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| {
        data.insert_temp(
            owner_cache_id(viewport),
            CachedKeyboardOwner { pass, owner },
        );
    });
}

/// The Section 1.999 main toolbar has just presented one of its owned menus.
/// Transfer the remainder of this pass, without overriding a modal or a field
/// that already owns submit/IME. Earlier input consumers are not replayed.
pub(crate) fn claim_main_popup_for_pass(ctx: &egui::Context) {
    if ctx.viewport_id() != egui::ViewportId::ROOT {
        return;
    }
    let Some(owner) = cached_keyboard_owner(ctx) else {
        // Standalone widget fixtures do not establish an App shortcut surface.
        // Leave the existing missing-owner fail-closed contract in place.
        return;
    };
    match owner {
        KeyboardOwner::Modal
        | KeyboardOwner::TextInput { .. }
        | KeyboardOwner::MainPopup { .. } => {
            return;
        }
        KeyboardOwner::ApplicationShortcut { scope }
            if scope != ShortcutScope::new(egui::ViewportId::ROOT, ShortcutSurface::Main) =>
        {
            return;
        }
        _ => {}
    }
    cache_keyboard_owner(
        ctx,
        KeyboardOwner::MainPopup {
            viewport: egui::ViewportId::ROOT,
        },
    );
}

pub(crate) fn keymap_owner_blocks_shortcuts(ctx: &egui::Context) -> bool {
    // Popup policy belongs to each surface's input handler. In particular,
    // viewer popups can block navigation while retaining rotation/zoom keys.
    if crate::ui_history_field::owns_pending_focus(ctx) {
        return true;
    }
    cached_keyboard_owner(ctx)
        .map(KeyboardOwner::blocks_legacy_keymap_shortcuts)
        // A keymap path without the App pass gate is an invalid route. Keep it
        // fail-closed instead of falling back to another egui ownership read.
        .unwrap_or(true)
}

#[cfg(test)]
#[path = "keyboard_input/popup_escape_tests.rs"]
mod popup_escape_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[expect(
        deprecated,
        reason = "Compare the 0.37 compatibility constructor with its exact replacement"
    )]
    fn migrated_id_keys_preserve_root_child_and_session_memory_identity() {
        let legacy = [
            egui::Id::new("content_restore_modal"),
            egui::Id::new(("keyboard_owner_for_pass", egui::ViewportId::ROOT)),
            egui::Id::new(42_u64),
        ];
        let migrated = [
            egui::Id::unique("content_restore_modal"),
            egui::Id::unique(("keyboard_owner_for_pass", egui::ViewportId::ROOT)),
            egui::Id::unique(42_u64),
        ];
        let ctx = egui::Context::default();
        for (legacy, migrated) in legacy.into_iter().zip(migrated) {
            assert_eq!(legacy, migrated);
            assert_eq!(
                legacy.with("child").with(("nested", 7_u64)),
                migrated.with("child").with(("nested", 7_u64))
            );
            ctx.data_mut(|data| data.insert_temp(legacy, 123_u64));
            assert_eq!(ctx.data(|data| data.get_temp::<u64>(migrated)), Some(123));
        }
    }

    fn scope(surface: ShortcutSurface) -> ShortcutScope {
        ShortcutScope::new(egui::ViewportId::ROOT, surface)
    }

    #[test]
    fn main_popup_open_transition_preserves_priority_and_expires_next_pass() {
        let ctx = egui::Context::default();
        let viewport = egui::ViewportId::ROOT;
        let popup = KeyboardOwner::MainPopup { viewport };
        let mut cases = vec![
            (KeyboardOwner::Modal, KeyboardOwner::Modal),
            (popup, popup),
            (KeyboardOwner::Unclaimed, popup),
            (
                KeyboardOwner::ApplicationShortcut {
                    scope: scope(ShortcutSurface::Main),
                },
                popup,
            ),
            (
                KeyboardOwner::FocusedUi {
                    viewport,
                    widget_id: egui::Id::unique("menu-row"),
                },
                popup,
            ),
        ];
        let viewer = KeyboardOwner::ApplicationShortcut {
            scope: scope(ShortcutSurface::Fullscreen),
        };
        cases.push((viewer, viewer));
        for phase in [
            TextInputPhase::Focused,
            TextInputPhase::PendingFocus,
            TextInputPhase::FocusRecovery,
            TextInputPhase::ImeComposing,
        ] {
            let text = KeyboardOwner::TextInput {
                viewport,
                widget_id: egui::Id::unique("field"),
                phase,
            };
            cases.push((text, text));
        }
        for (before, expected) in cases {
            ctx.run_ui(Default::default(), |ui| {
                assert!(cached_keyboard_owner(ui.ctx()).is_none());
                claim_main_popup_for_pass(ui.ctx());
                assert!(
                    cached_keyboard_owner(ui.ctx()).is_none(),
                    "do not invent a missing App owner"
                );
                cache_keyboard_owner(ui.ctx(), before);
                claim_main_popup_for_pass(ui.ctx());
                assert_eq!(cached_keyboard_owner(ui.ctx()), Some(expected));
                claim_main_popup_for_pass(ui.ctx());
                assert_eq!(
                    cached_keyboard_owner(ui.ctx()),
                    Some(expected),
                    "idempotent within pass"
                );
            })
            .drop_without_applying_deltas();
        }
        ctx.run_ui(Default::default(), |ui| {
            assert!(
                cached_keyboard_owner(ui.ctx()).is_none(),
                "no claim survives to the next pass"
            );
        })
        .drop_without_applying_deltas();
    }

    #[test]
    fn popup_presence_preserves_cached_keymap_owner_rules() {
        let ctx = egui::Context::default();
        for (surface, focused_ui) in [
            (ShortcutSurface::Main, false),
            (ShortcutSurface::Main, true),
            (ShortcutSurface::Fullscreen, false),
            (ShortcutSurface::Fullscreen, true),
        ] {
            ctx.run_ui(egui::RawInput::default(), |ui| {
                assert!(keymap_owner_blocks_shortcuts(ui.ctx()), "missing pass owner stays fail-closed");
                let owner = if focused_ui {
                    KeyboardOwner::FocusedUi {
                        viewport: egui::ViewportId::ROOT,
                        widget_id: egui::Id::unique("non-text-control"),
                    }
                } else {
                    KeyboardOwner::ApplicationShortcut {
                        scope: scope(surface),
                    }
                };
                cache_keyboard_owner(ui.ctx(), owner);
                let baseline = keymap_owner_blocks_shortcuts(ui.ctx());
                assert_eq!(baseline, owner.blocks_legacy_keymap_shortcuts());
                egui::Popup::open_id(ui.ctx(), egui::Id::unique("retained-menu"));
                assert!(popup_owns_keyboard(ui.ctx()));
                assert_eq!(keymap_owner_blocks_shortcuts(ui.ctx()), baseline,
                    "{surface:?}: the caller owns popup policy, including an embedded viewer in ROOT");
                egui::Popup::close_all(ui.ctx());
                assert_eq!(keymap_owner_blocks_shortcuts(ui.ctx()), baseline);
            })
            .drop_without_applying_deltas();
        }
    }

    fn snapshot() -> KeyboardOwnershipSnapshot {
        KeyboardOwnershipSnapshot {
            viewport: egui::ViewportId::ROOT,
            viewport_focused: true,
            modal: false,
            breadcrumb_popup_open: false,
            text_input: None,
            focused_ui: None,
            shortcut_scope: Some(scope(ShortcutSurface::Main)),
        }
    }

    #[test]
    fn main_popup_claim_is_scoped_and_blocks_all_shortcut_projections() {
        let child = egui::ViewportId(egui::Id::unique("popup-viewer"));
        for (viewport, surface) in [
            (egui::ViewportId::ROOT, ShortcutSurface::Main),
            (egui::ViewportId::ROOT, ShortcutSurface::Fullscreen),
            (child, ShortcutSurface::Fullscreen),
            (child, ShortcutSurface::Main),
        ] {
            let mut input = snapshot();
            input.viewport = viewport;
            input.shortcut_scope = Some(ShortcutScope::new(viewport, surface));
            let baseline = decide_keyboard_owner(input);
            input.breadcrumb_popup_open = true;
            let owner = decide_keyboard_owner(input);
            if viewport == egui::ViewportId::ROOT && surface == ShortcutSurface::Main {
                assert_eq!(owner, KeyboardOwner::MainPopup { viewport });
                assert!(owner.blocks_main_shortcut_phase());
                assert!(owner.blocks_legacy_main_shortcuts());
                assert!(owner.blocks_legacy_keymap_shortcuts());
                assert!(owner.shortcut_permit().is_none());
                assert!(owner.fullscreen_raw_key_permit().is_none());
                assert!(
                    owner
                        .edit_history_key_permit(viewport, false, false)
                        .is_none()
                );
                // Menu-row focus must not restore grid raw keys, but a field's
                // actual text/IME/submit claim always retains its ownership.
                input.focused_ui = Some(egui::Id::unique("popup-row"));
                assert_eq!(decide_keyboard_owner(input), owner);
                for phase in [
                    TextInputPhase::PendingFocus,
                    TextInputPhase::Focused,
                    TextInputPhase::FocusRecovery,
                    TextInputPhase::ImeComposing,
                ] {
                    let widget_id = egui::Id::unique("popup-text");
                    input.text_input = Some(TextInputClaim::new(widget_id, phase));
                    assert_eq!(
                        decide_keyboard_owner(input),
                        KeyboardOwner::TextInput {
                            viewport,
                            widget_id,
                            phase
                        }
                    );
                }
            } else {
                assert_eq!(
                    owner, baseline,
                    "{viewport:?} {surface:?}: keep viewer policy"
                );
            }
            input.modal = true;
            assert_eq!(decide_keyboard_owner(input), KeyboardOwner::Modal);
        }
    }

    #[test]
    fn keyboard_owner_decision_covers_every_owner_and_text_phase() {
        let text_id = egui::Id::unique("text");
        let ui_id = egui::Id::unique("focused-ui");

        let mut input = snapshot();
        input.text_input = Some(TextInputClaim::new(text_id, TextInputPhase::Focused));
        assert_eq!(
            decide_keyboard_owner(input),
            KeyboardOwner::TextInput {
                viewport: egui::ViewportId::ROOT,
                widget_id: text_id,
                phase: TextInputPhase::Focused,
            }
        );

        let mut input = snapshot();
        input.text_input = Some(TextInputClaim::new(text_id, TextInputPhase::PendingFocus));
        assert_eq!(
            decide_keyboard_owner(input),
            KeyboardOwner::TextInput {
                viewport: egui::ViewportId::ROOT,
                widget_id: text_id,
                phase: TextInputPhase::PendingFocus,
            }
        );

        let mut input = snapshot();
        input.text_input = Some(TextInputClaim::new(
            egui::Id::NULL,
            TextInputPhase::ImeComposing,
        ));
        assert_eq!(
            decide_keyboard_owner(input),
            KeyboardOwner::TextInput {
                viewport: egui::ViewportId::ROOT,
                widget_id: egui::Id::NULL,
                phase: TextInputPhase::ImeComposing,
            }
        );

        let mut input = snapshot();
        input.focused_ui = Some(ui_id);
        assert_eq!(
            decide_keyboard_owner(input),
            KeyboardOwner::FocusedUi {
                viewport: egui::ViewportId::ROOT,
                widget_id: ui_id,
            }
        );

        assert_eq!(
            decide_keyboard_owner(snapshot()),
            KeyboardOwner::ApplicationShortcut {
                scope: scope(ShortcutSurface::Main)
            }
        );

        let mut input = snapshot();
        input.shortcut_scope = None;
        assert_eq!(decide_keyboard_owner(input), KeyboardOwner::Unclaimed);
    }

    #[test]
    fn modal_outranks_every_other_keyboard_claim() {
        let mut input = snapshot();
        input.modal = true;
        input.viewport_focused = false;
        input.text_input = Some(TextInputClaim::new(
            egui::Id::unique("text"),
            TextInputPhase::Focused,
        ));
        input.focused_ui = Some(egui::Id::unique("ui"));
        input.shortcut_scope = Some(scope(ShortcutSurface::Fullscreen));
        assert_eq!(decide_keyboard_owner(input), KeyboardOwner::Modal);
    }

    #[test]
    fn ime_composing_is_text_input_even_with_generic_focused_ui() {
        let mut input = snapshot();
        input.text_input = Some(TextInputClaim::new(
            egui::Id::unique("ime-widget"),
            TextInputPhase::ImeComposing,
        ));
        input.focused_ui = Some(egui::Id::unique("ime-widget"));
        assert!(matches!(
            decide_keyboard_owner(input),
            KeyboardOwner::TextInput {
                phase: TextInputPhase::ImeComposing,
                ..
            }
        ));
    }

    #[test]
    fn bookmark_draft_without_live_claim_does_not_own_keyboard() {
        let bookmark_title_draft = Some(String::from("draft"));
        assert!(bookmark_title_draft.is_some());
        // Draft/session state is intentionally absent from the snapshot.
        assert_eq!(
            decide_keyboard_owner(snapshot()),
            KeyboardOwner::ApplicationShortcut {
                scope: scope(ShortcutSurface::Main)
            }
        );
    }

    #[test]
    fn pending_focus_claim_clears_when_target_focuses() {
        let widget_id = egui::Id::unique("target");
        let claim = Some(PendingTextInputFocusClaim::new(
            egui::ViewportId::ROOT,
            widget_id,
            10,
        ));
        let transition = transition_pending_focus_claim(
            claim,
            PendingFocusEvent::ObservePass {
                viewport: egui::ViewportId::ROOT,
                pass: 11,
                focused_widget: Some(widget_id),
            },
        );
        assert_eq!(transition.claim, None);
        assert_eq!(
            transition.ownership,
            Some((egui::ViewportId::ROOT, widget_id, TextInputPhase::Focused))
        );
    }

    #[test]
    fn pending_focus_claim_clears_when_another_widget_focuses() {
        let claim = Some(PendingTextInputFocusClaim::new(
            egui::ViewportId::ROOT,
            egui::Id::unique("target"),
            10,
        ));
        let transition = transition_pending_focus_claim(
            claim,
            PendingFocusEvent::ObservePass {
                viewport: egui::ViewportId::ROOT,
                pass: 11,
                focused_widget: Some(egui::Id::unique("other")),
            },
        );
        assert_eq!(transition.claim, None);
        assert_eq!(transition.ownership, None);
    }

    #[test]
    fn pending_focus_claim_clears_when_editing_ends() {
        let claim = Some(PendingTextInputFocusClaim::new(
            egui::ViewportId::ROOT,
            egui::Id::unique("target"),
            10,
        ));
        let transition = transition_pending_focus_claim(claim, PendingFocusEvent::EditingEnded);
        assert_eq!(transition.claim, None);
        assert_eq!(transition.ownership, None);
    }

    #[test]
    fn pending_focus_claim_expires_after_one_unfocused_pass() {
        let widget_id = egui::Id::unique("target");
        let claim = Some(PendingTextInputFocusClaim::new(
            egui::ViewportId::ROOT,
            widget_id,
            10,
        ));
        let protected_pass = transition_pending_focus_claim(
            claim,
            PendingFocusEvent::ObservePass {
                viewport: egui::ViewportId::ROOT,
                pass: 11,
                focused_widget: None,
            },
        );
        assert_eq!(protected_pass.claim, claim);
        assert_eq!(
            protected_pass.ownership,
            Some((
                egui::ViewportId::ROOT,
                widget_id,
                TextInputPhase::PendingFocus
            ))
        );

        let expired = transition_pending_focus_claim(
            protected_pass.claim,
            PendingFocusEvent::ObservePass {
                viewport: egui::ViewportId::ROOT,
                pass: 12,
                focused_widget: None,
            },
        );
        assert_eq!(expired.claim, None);
        assert_eq!(expired.ownership, None);
    }

    #[test]
    fn another_viewport_does_not_age_or_use_pending_focus_claim() {
        let claim = Some(PendingTextInputFocusClaim::new(
            egui::ViewportId::from_hash_of("child"),
            egui::Id::unique("target"),
            10,
        ));
        let transition = transition_pending_focus_claim(
            claim,
            PendingFocusEvent::ObservePass {
                viewport: egui::ViewportId::ROOT,
                pass: 100,
                focused_widget: None,
            },
        );
        assert_eq!(transition.claim, claim);
        assert_eq!(transition.ownership, None);
    }

    #[test]
    fn shortcut_permit_is_issued_only_by_application_shortcut_owner() {
        let shortcut_scope = scope(ShortcutSurface::Fullscreen);
        let owner = KeyboardOwner::ApplicationShortcut {
            scope: shortcut_scope,
        };
        assert_eq!(
            owner.shortcut_permit().map(ShortcutPermit::scope),
            Some(shortcut_scope)
        );
        for owner in [
            KeyboardOwner::Modal,
            KeyboardOwner::MainPopup {
                viewport: egui::ViewportId::ROOT,
            },
            KeyboardOwner::TextInput {
                viewport: egui::ViewportId::ROOT,
                widget_id: egui::Id::unique("text"),
                phase: TextInputPhase::Focused,
            },
            KeyboardOwner::FocusedUi {
                viewport: egui::ViewportId::ROOT,
                widget_id: egui::Id::unique("ui"),
            },
            KeyboardOwner::Unclaimed,
        ] {
            assert_eq!(owner.shortcut_permit(), None, "{owner:?}");
        }
    }

    #[test]
    fn edit_history_key_permit_covers_every_owner_phase_popup_and_text_focus() {
        let viewport = egui::ViewportId::ROOT;
        let widget_id = egui::Id::unique("history-focus");
        // Columns: no menu/no text, no menu/text, menu/no text, menu/text.
        let mut owners = vec![
            (KeyboardOwner::Modal, [true, false, true, false]),
            (KeyboardOwner::MainPopup { viewport }, [false; 4]),
            (KeyboardOwner::Unclaimed, [true, false, true, false]),
            (
                KeyboardOwner::FocusedUi {
                    viewport,
                    widget_id,
                },
                [true, false, false, false],
            ),
            (
                KeyboardOwner::ApplicationShortcut {
                    scope: scope(ShortcutSurface::Main),
                },
                [true, false, true, false],
            ),
            (
                KeyboardOwner::ApplicationShortcut {
                    scope: scope(ShortcutSurface::Fullscreen),
                },
                [true, false, true, false],
            ),
        ];
        for phase in [
            TextInputPhase::PendingFocus,
            TextInputPhase::Focused,
            TextInputPhase::FocusRecovery,
            TextInputPhase::ImeComposing,
        ] {
            owners.push((
                KeyboardOwner::TextInput {
                    viewport,
                    widget_id,
                    phase,
                },
                [
                    phase == TextInputPhase::PendingFocus,
                    false,
                    phase == TextInputPhase::PendingFocus,
                    false,
                ],
            ));
        }
        for (owner, expected) in owners {
            let mut column = 0;
            for popup_open in [false, true] {
                for text_edit_focused in [false, true] {
                    assert_eq!(
                        owner
                            .edit_history_key_permit(viewport, popup_open, text_edit_focused)
                            .is_some(),
                        expected[column],
                        "{owner:?}, popup={popup_open}, text={text_edit_focused}"
                    );
                    column += 1;
                }
            }
        }
        let ctx = egui::Context::default();
        let sibling = KeyboardOwner::FocusedUi {
            viewport: egui::ViewportId::from_hash_of("sibling"),
            widget_id,
        }
        .edit_history_key_permit(ctx.viewport_id(), false, false)
        .unwrap();
        assert!(!sibling.allows(&ctx));
    }

    #[test]
    fn fullscreen_raw_key_permit_blocks_text_phases_but_allows_focused_ui() {
        for phase in [
            TextInputPhase::PendingFocus,
            TextInputPhase::Focused,
            TextInputPhase::FocusRecovery,
            TextInputPhase::ImeComposing,
        ] {
            let owner = KeyboardOwner::TextInput {
                viewport: egui::ViewportId::ROOT,
                widget_id: egui::Id::unique("text"),
                phase,
            };
            assert_eq!(owner.fullscreen_raw_key_permit(), None, "{phase:?}");
        }

        assert!(
            KeyboardOwner::FocusedUi {
                viewport: egui::ViewportId::ROOT,
                widget_id: egui::Id::unique("slider"),
            }
            .fullscreen_raw_key_permit()
            .is_some()
        );
        assert!(
            KeyboardOwner::ApplicationShortcut {
                scope: scope(ShortcutSurface::Fullscreen),
            }
            .fullscreen_raw_key_permit()
            .is_some()
        );
        assert_eq!(
            KeyboardOwner::ApplicationShortcut {
                scope: scope(ShortcutSurface::Main),
            }
            .fullscreen_raw_key_permit(),
            None
        );
    }

    #[test]
    fn focused_pass_issues_discrete_and_current_level_permits() {
        let viewport = egui::ViewportId::from_hash_of(7_u64);
        let permits = decide_keyboard_input_permits(viewport, true, false);
        assert_eq!(
            permits.discrete.map(DiscreteKeyInputPermit::source),
            Some(DiscreteKeyInputSource::FocusedViewport)
        );
        assert_eq!(
            permits.current_level.map(FocusedKeyStatePermit::viewport),
            Some(viewport)
        );
    }

    #[test]
    fn routed_edge_keeps_only_discrete_input_after_focus_loss() {
        let viewport = egui::ViewportId::from_hash_of(8_u64);
        let permits = decide_keyboard_input_permits(viewport, false, true);
        assert_eq!(
            permits.discrete.map(DiscreteKeyInputPermit::source),
            Some(DiscreteKeyInputSource::RoutedKeyEdge)
        );
        assert_eq!(permits.current_level, None);
    }

    #[test]
    fn unfocused_pass_without_routed_edge_has_no_keyboard_permit() {
        let viewport = egui::ViewportId::from_hash_of(9_u64);
        assert_eq!(
            decide_keyboard_input_permits(viewport, false, false),
            KeyboardInputPermits::default()
        );
    }

    #[test]
    fn legacy_main_shortcut_projection_matches_previous_inputs() {
        for viewport_focused in [false, true] {
            for modal in [false, true] {
                for tracked_text_focus in [false, true] {
                    for ime_composing in [false, true] {
                        for wants_keyboard_input in [false, true] {
                            let old_answer = modal || tracked_text_focus || ime_composing;
                            let mut input = snapshot();
                            input.viewport_focused = viewport_focused;
                            input.modal = modal;
                            input.text_input = tracked_text_focus
                                .then(|| {
                                    TextInputClaim::new(
                                        egui::Id::unique("tracked-text"),
                                        TextInputPhase::Focused,
                                    )
                                })
                                .or_else(|| {
                                    ime_composing.then(|| {
                                        TextInputClaim::new(
                                            egui::Id::unique("ime-text"),
                                            TextInputPhase::ImeComposing,
                                        )
                                    })
                                });
                            input.focused_ui =
                                wants_keyboard_input.then(|| egui::Id::unique("egui-owner"));
                            input.shortcut_scope =
                                viewport_focused.then(|| scope(ShortcutSurface::Main));
                            assert_eq!(
                                decide_keyboard_owner(input).blocks_legacy_main_shortcuts(),
                                old_answer,
                                "focused={viewport_focused} modal={modal} tracked={tracked_text_focus} ime={ime_composing} wants={wants_keyboard_input}"
                            );
                        }
                    }
                }
            }
        }

        let mut fullscreen_scope = snapshot();
        fullscreen_scope.viewport_focused = false;
        fullscreen_scope.shortcut_scope = Some(scope(ShortcutSurface::Fullscreen));
        assert!(
            decide_keyboard_owner(fullscreen_scope).blocks_legacy_main_shortcuts(),
            "the former viewer_session/deferred-reopen gate still blocks grid shortcuts"
        );
    }

    #[test]
    fn legacy_keymap_projection_matches_previous_wants_keyboard_input_gate() {
        for viewport_focused in [false, true] {
            for wants_keyboard_input in [false, true] {
                let mut input = snapshot();
                input.viewport_focused = viewport_focused;
                input.focused_ui = wants_keyboard_input.then(|| egui::Id::unique("egui-owner"));
                input.shortcut_scope = viewport_focused.then(|| scope(ShortcutSurface::Main));
                assert_eq!(
                    decide_keyboard_owner(input).blocks_legacy_keymap_shortcuts(),
                    wants_keyboard_input
                );
            }
        }

        for phase in [
            TextInputPhase::Focused,
            TextInputPhase::FocusRecovery,
            TextInputPhase::ImeComposing,
        ] {
            let mut input = snapshot();
            input.focused_ui = Some(egui::Id::unique("egui-text-owner"));
            input.text_input = Some(TextInputClaim::new(egui::Id::unique("tracked-text"), phase));
            assert!(
                decide_keyboard_owner(input).blocks_legacy_keymap_shortcuts(),
                "{phase:?} must preserve the prior wants_keyboard_input=true answer"
            );
        }

        let mut pending = snapshot();
        pending.text_input = Some(TextInputClaim::new(
            egui::Id::unique("pending"),
            TextInputPhase::PendingFocus,
        ));
        assert!(
            !decide_keyboard_owner(pending).blocks_legacy_keymap_shortcuts(),
            "S3 must not activate PendingFocus as a new keymap block"
        );
    }
}

#[cfg(test)]
mod input_projection_tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn section1723_fullscreen_escape_claim_is_logical_and_viewport_local() {
        let _input = crate::key_input::lock_test_input();
        let child = egui::ViewportId::from_hash_of("fixed-escape-child");
        for viewport in [egui::ViewportId::ROOT, child] {
            let sibling = if viewport == child {
                egui::ViewportId::ROOT
            } else {
                child
            };
            let ctx = egui::Context::default();
            ctx.begin_pass(egui::RawInput {
                viewport_id: viewport,
                // egui requires the pass's viewport to be listed in RawInput.
                viewports: [
                    (egui::ViewportId::ROOT, egui::ViewportInfo::default()),
                    (
                        child,
                        egui::ViewportInfo {
                            parent: Some(egui::ViewportId::ROOT),
                            ..Default::default()
                        },
                    ),
                ]
                .into_iter()
                .collect(),
                events: vec![
                    local_key_event(egui::Key::Escape, egui::Modifiers::SHIFT),
                    local_key_event(egui::Key::Escape, egui::Modifiers::ALT),
                    local_key_event(egui::Key::Escape, egui::Modifiers::CTRL),
                    local_key_event(egui::Key::Escape, egui::Modifiers::COMMAND),
                    local_key_event(egui::Key::Z, egui::Modifiers::CTRL),
                ],
                ..Default::default()
            });
            let mut shift = local_key_edge(viewport, egui::Key::Escape, false, false);
            shift.shift = true;
            let mut alt_repeat = shift;
            alt_repeat.shift = false;
            alt_repeat.alt = true;
            alt_repeat.repeat = true;
            let mut release = shift;
            release.pressed = false;
            crate::key_input::set_test_routed_frame(vec![
                shift,
                alt_repeat,
                release,
                local_key_edge(viewport, egui::Key::Escape, true, false),
                local_key_edge(viewport, egui::Key::Z, true, false),
                local_key_edge(sibling, egui::Key::Escape, false, false),
            ]);
            let permit = KeyboardOwner::FocusedUi {
                viewport,
                widget_id: egui::Id::unique("fixed-escape-control"),
            }
            .fullscreen_raw_key_permit()
            .unwrap();
            assert!(consume_fullscreen_raw_key(
                &ctx,
                permit,
                egui::Modifiers::NONE,
                egui::Key::Escape
            ));
            assert!(!crate::key_input::pressed_key_down(viewport, |edge| {
                edge.virtual_key == 0x1B && !edge.ctrl
            }));
            assert!(crate::key_input::pressed_key_down(viewport, |edge| {
                edge.virtual_key == 0x1B && edge.ctrl
            }));
            assert!(crate::key_input::pressed_key_down(viewport, |edge| edge
                .virtual_key
                == 0x5A));
            assert!(crate::key_input::pressed_key_down(sibling, |edge| edge
                .virtual_key
                == 0x1B));
            assert!(!ctx.input(|input| input.events.iter().any(|event| {
                matches!(event, egui::Event::Key { key: egui::Key::Escape, modifiers, .. }
                    if !modifiers.ctrl && !modifiers.command)
            })));
            assert!(ctx.input(|input| input.events.iter().any(|event| {
                matches!(event, egui::Event::Key { key: egui::Key::Escape, modifiers, .. }
                    if modifiers.command)
            })));
            // The Ctrl/Command-only remainder must not claim native presses.
            assert!(!consume_fullscreen_raw_key(
                &ctx,
                permit,
                egui::Modifiers::NONE,
                egui::Key::Escape
            ));
            assert_eq!(
                crate::key_input::consume_key_edges(viewport, |edge| {
                    edge.virtual_key == 0x1B && !edge.ctrl
                }),
                (false, true),
                "fixed Escape claims presses/repeats but leaves the release"
            );
            ctx.end_pass().drop_without_applying_deltas();
            crate::key_input::clear_test_frame();
        }
    }

    #[test]
    #[cfg(windows)]
    fn section1723_fixed_escape_claim_requires_egui_consumption() {
        let _input = crate::key_input::lock_test_input();
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput::default());
        let mut edge = local_key_edge(egui::ViewportId::ROOT, egui::Key::Escape, false, false);
        edge.shift = true;
        crate::key_input::set_test_frame(vec![edge]);
        assert!(!consume_fixed_escape(&ctx, ctx.viewport_id()));
        assert!(crate::key_input::pressed_key_down(
            ctx.viewport_id(),
            |edge| { edge.virtual_key == 0x1B }
        ));
        ctx.end_pass().drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
    }

    fn local_key_event(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[cfg(windows)]
    fn local_key_edge(
        viewport: egui::ViewportId,
        key: egui::Key,
        ctrl: bool,
        extended: bool,
    ) -> crate::key_input::KeyEdge {
        crate::key_input::KeyEdge {
            operation_id: crate::key_input::KeyOperationId::unassigned(),
            source_hwnd: 0,
            source_viewport: viewport,
            virtual_key: crate::keymap::KeyName::from_egui(key).unwrap().to_vk(),
            scan_code: 0,
            extended,
            pressed: true,
            repeat: false,
            ctrl,
            shift: false,
            alt: false,
        }
    }

    #[test]
    fn flipbook_local_key_claim_consumes_all_nine_keys_in_both_deliveries() {
        let _input = crate::key_input::lock_test_input();
        for key in [
            egui::Key::Space,
            egui::Key::ArrowLeft,
            egui::Key::ArrowRight,
            egui::Key::ArrowUp,
            egui::Key::ArrowDown,
            egui::Key::Home,
            egui::Key::End,
            egui::Key::Enter,
            egui::Key::Escape,
        ] {
            let ctx = egui::Context::default();
            ctx.begin_pass(egui::RawInput {
                events: vec![
                    local_key_event(key, egui::Modifiers::NONE),
                    local_key_event(egui::Key::A, egui::Modifiers::NONE),
                ],
                ..Default::default()
            });
            #[cfg(windows)]
            let sibling = egui::ViewportId::from_hash_of("local-claim-sibling");
            #[cfg(windows)]
            crate::key_input::set_test_routed_frame(vec![
                local_key_edge(egui::ViewportId::ROOT, key, false, false),
                // Enter keeps the existing behavior of claiming main and numpad twins.
                local_key_edge(egui::ViewportId::ROOT, key, false, true),
                local_key_edge(egui::ViewportId::ROOT, egui::Key::A, false, false),
                local_key_edge(sibling, key, false, false),
            ]);
            claim_local_key(&ctx, key, true);
            assert!(!ctx.input(|input| input.key_pressed(key)), "{key:?}");
            assert!(ctx.input(|input| input.key_pressed(egui::Key::A)));
            #[cfg(windows)]
            {
                let vk = crate::keymap::KeyName::from_egui(key).unwrap().to_vk();
                assert!(
                    !crate::key_input::pressed_key_down(egui::ViewportId::ROOT, |edge| edge
                        .virtual_key
                        == vk),
                    "{key:?}"
                );
                assert!(crate::key_input::pressed_key_down(
                    egui::ViewportId::ROOT,
                    |edge| edge.virtual_key == 0x41
                ));
                assert!(crate::key_input::pressed_key_down(sibling, |edge| edge
                    .virtual_key
                    == vk));
            }
            let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
        }
    }

    #[test]
    fn local_key_claim_preserves_history_modifiers_and_popup_escape_policy() {
        let _input = crate::key_input::lock_test_input();
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput {
            events: vec![
                local_key_event(egui::Key::ArrowDown, egui::Modifiers::CTRL),
                local_key_event(egui::Key::Escape, egui::Modifiers::CTRL),
            ],
            ..Default::default()
        });
        #[cfg(windows)]
        crate::key_input::set_test_frame(vec![
            local_key_edge(egui::ViewportId::ROOT, egui::Key::ArrowDown, true, false),
            local_key_edge(egui::ViewportId::ROOT, egui::Key::Escape, true, false),
        ]);
        claim_history_key(&ctx, egui::Key::ArrowDown);
        assert!(ctx.input(|input| input.key_pressed(egui::Key::ArrowDown)));
        claim_popup_escape(&ctx);
        assert!(!ctx.input(|input| input.key_pressed(egui::Key::Escape)));
        #[cfg(windows)]
        {
            assert!(crate::key_input::pressed_key_down(
                egui::ViewportId::ROOT,
                |edge| edge.virtual_key == 0x28
            ));
            assert!(!crate::key_input::pressed_key_down(
                egui::ViewportId::ROOT,
                |edge| edge.virtual_key == 0x1B
            ));
        }
        let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
    }

    #[test]
    fn section1708_text_submit_claim_is_viewport_local_and_preserves_other_keys() {
        let _input = crate::key_input::lock_test_input();
        let ctx = egui::Context::default();
        let field = egui::Id::unique("submitted-field");
        ctx.begin_pass(egui::RawInput {
            events: [egui::Key::Enter, egui::Key::ArrowDown]
                .into_iter()
                .map(|key| egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .collect(),
            ..Default::default()
        });
        ctx.memory_mut(|memory| memory.request_focus(field));
        #[cfg(windows)]
        let sibling = egui::ViewportId::from_hash_of("submit-sibling");
        #[cfg(windows)]
        {
            let edge = |viewport, virtual_key, extended| crate::key_input::KeyEdge {
                operation_id: crate::key_input::KeyOperationId::unassigned(),
                source_hwnd: 0,
                source_viewport: viewport,
                virtual_key,
                scan_code: 0,
                extended,
                pressed: true,
                repeat: false,
                ctrl: false,
                shift: false,
                alt: false,
            };
            crate::key_input::set_test_routed_frame(vec![
                edge(egui::ViewportId::ROOT, 0x0D, false),
                edge(egui::ViewportId::ROOT, 0x0D, true),
                edge(egui::ViewportId::ROOT, 0x28, false),
                edge(sibling, 0x0D, false),
            ]);
        }
        claim_text_input_submit(&ctx, field);
        assert!(ctx.memory(|memory| memory.focused()).is_none());
        assert!(!ctx.input(|input| input.key_pressed(egui::Key::Enter)));
        assert!(ctx.input(|input| input.key_pressed(egui::Key::ArrowDown)));
        #[cfg(windows)]
        {
            assert!(!crate::key_input::pressed_key_down(
                egui::ViewportId::ROOT,
                |edge| { edge.virtual_key == 0x0D }
            ));
            assert!(crate::key_input::pressed_key_down(
                egui::ViewportId::ROOT,
                |edge| { edge.virtual_key == 0x28 }
            ));
            assert!(crate::key_input::pressed_key_down(sibling, |edge| {
                edge.virtual_key == 0x0D
            }));
        }
        let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
    }

    #[test]
    fn clipboard_semantic_requests_keep_copy_cut_separate_from_paste() {
        assert_eq!(
            clipboard_semantic_requests(&[
                egui::Event::Copy,
                egui::Event::Paste("text".into()),
                egui::Event::Cut,
                egui::Event::Copy,
            ]),
            (true, true)
        );
        assert_eq!(
            clipboard_semantic_requests(&[egui::Event::Paste("text".into())]),
            (false, false)
        );
    }
}

#[cfg(test)]
mod pass_input_owner_tests {
    fn input(viewport: egui::ViewportId) -> egui::RawInput {
        let mut input = egui::RawInput {
            viewport_id: viewport,
            focused: true,
            ..Default::default()
        };
        input.viewports.entry(viewport).or_default();
        input
    }

    #[test]
    fn d3_text_owner_snapshot_is_viewport_local_and_expires_each_pass() {
        let ctx = egui::Context::default();
        crate::ime_focus::install_ime_input_policy(&ctx);
        let child = egui::ViewportId::from_hash_of("picker-text-child");
        let field = egui::Id::unique("picker-text");
        let mut text = String::new();
        ctx.set_embed_viewports(false);
        // ROOT keeps declaring the child, or egui retires it together with its focus.
        // Its snapshot includes the reported child but its local text owner is empty.
        let root = || {
            let mut root_input = input(egui::ViewportId::ROOT);
            root_input.viewports.entry(child).or_default();
            ctx.run_ui(root_input, |ui| {
                ui.ctx()
                    .show_viewport_deferred(child, Default::default(), |_, _| {});
                assert_eq!(super::text_input_at_pass_start(ui.ctx()), None);
            })
            .drop_without_applying_deltas();
        };
        root();
        ctx.run_ui(input(child), |ui| {
            ui.add(egui::TextEdit::singleline(&mut text).id(field))
                .request_focus();
        })
        .drop_without_applying_deltas();
        root();
        ctx.run_ui(input(child), |ui| {
            assert_eq!(super::text_input_at_pass_start(ui.ctx()), Some(field));
            ui.ctx().memory_mut(|memory| memory.surrender_focus(field));
        })
        .drop_without_applying_deltas();
        ctx.run_ui(input(child), |ui| {
            assert_eq!(super::text_input_at_pass_start(ui.ctx()), None);
        })
        .drop_without_applying_deltas();
    }

    #[test]
    fn d3_text_owner_snapshot_precedes_escape_and_ignores_live_focus_changes() {
        let ctx = egui::Context::default();
        crate::ime_focus::install_ime_input_policy(&ctx);
        let field = egui::Id::unique("picker-escape-text");
        let mut text = String::new();
        ctx.run_ui(input(egui::ViewportId::ROOT), |ui| {
            ui.add(egui::TextEdit::singleline(&mut text).id(field))
                .request_focus();
        })
        .drop_without_applying_deltas();
        let mut escape = input(egui::ViewportId::ROOT);
        escape.events.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        ctx.run_ui(escape, |ui| {
            assert_eq!(ui.ctx().memory(|memory| memory.focused()), None);
            assert_eq!(super::text_input_at_pass_start(ui.ctx()), Some(field));
        })
        .drop_without_applying_deltas();
        ctx.run_ui(input(egui::ViewportId::ROOT), |ui| {
            ui.ctx().memory_mut(|memory| memory.request_focus(field));
            assert_eq!(super::text_input_at_pass_start(ui.ctx()), None);
        })
        .drop_without_applying_deltas();
    }
}
