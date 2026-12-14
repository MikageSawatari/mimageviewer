//! Name and license memo use the production modal and App input phases.
use super::*;

enum Field {
    Name,
    Memo,
}

impl Adapter for Field {
    fn label(&self) -> String {
        match self {
            Self::Name => "user upscale name",
            Self::Memo => "user upscale memo",
        }
        .into()
    }

    fn open(&self, app: &mut App, _ctx: &egui::Context) {
        app.prepare_user_model_typing_for_test();
    }

    fn locator(&self) -> Locator {
        Locator::Id(egui::Id::unique(match self {
            Self::Name => "user-upscale-name",
            Self::Memo => "user-upscale-memo",
        }))
    }

    fn draft<'a>(&self, app: &'a App) -> &'a str {
        let (name, memo, _) = app.user_model_typing_state_for_test();
        match self {
            Self::Name => name,
            Self::Memo => memo,
        }
    }

    fn opens_focused(&self) -> bool {
        false
    }
    fn opening_frame(&self) -> u64 {
        DIALOG_OPENING_FRAME
    }

    fn check_idle(&self, app: &App) {
        assert!(app.user_upscale_modal_open());
        assert!(
            app.user_model_typing_state_for_test().2,
            "typing must not register, rename or start inference"
        );
        assert!(
            app.search_pending.is_none()
                && app.favsearch_pending.is_none()
                && app.tag_view_pending.is_none()
                && app.global_search.pending.is_none()
        );
    }
}

fn harness(field: Field) -> Harness<Field> {
    let mut env = fixture();
    let paths = super::search::seed_images(&mut env);
    Harness::new_with_measurement(env, field, paths, false)
}

#[test]
fn typing_user_upscale_name_ascii() {
    harness(Field::Name).type_text("alp");
}
#[test]
fn typing_user_upscale_name_ime() {
    harness(Field::Name).compose_ime(&["k", "か", "かな"], "かな");
}
#[test]
fn typing_user_upscale_memo_ascii() {
    harness(Field::Memo).type_text("alp");
}
#[test]
fn typing_user_upscale_memo_ime() {
    harness(Field::Memo).compose_ime(&["k", "か", "かな"], "かな");
}
