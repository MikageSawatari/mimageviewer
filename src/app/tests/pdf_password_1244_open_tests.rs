//! Sections 1.1244 / 1.1242: attempted credentials never replace a cold source session.
use super::*;

fn open_candidate(app: &mut App, path: &Path, entered: Option<String>) {
    app.settings.auto_fullscreen_zip_pdf = false;
    app.settings.follow_document_reading_direction = false;
    assert!(matches!(
        app.load_pdf_as_folder_with_prepared_pages_and_restore(
            path.to_path_buf(),
            None,
            OpenRequestOwner::Navigation,
            entered.map(|value| PdfOpenPassword::entered(value, false)),
            None,
            StartupListIntent::ExplicitList,
            None,
            Some(OpenPathKind::PdfFile(PdfFileOpenProof {
                warm: None,
                want_direction: false,
            })),
        ),
        FolderOpenOutcome::Loaded
    ));
    assert!(matches!(
        app.pdf_enumerate_pending.as_ref().unwrap().5,
        PdfOpenPhase::ColdCandidate { .. }
    ));
}

fn fail_candidate(app: &mut App, path: &Path) {
    // A warm open prepares its rows first; verification is polled only after that.
    app.finish_page_identity_preparation_for_test();
    app.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
        crate::pdf_loader::completed_enumerate_result_handle(
            path,
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                crate::pdf_loader::PdfReadError::PasswordRequired,
            )),
        );
    app.poll_pdf_enumerate();
}

#[test]
fn pdf_password_1244_session_failure_and_cancel_preserve_mounted_password() {
    let mut app = phase_c_support::setup_app();
    let a = app.tmp.path().join("a.pdf");
    let b = app.tmp.path().join("b.pdf");
    std::fs::write(&b, b"%PDF-1.4\n").unwrap();
    let _pool = crate::pdf_loader::TestPdfEnumeratePool::new(&b);
    app.install_new_items(
        (0..2)
            .map(|page_num| GridItem::PdfPage {
                pdf_path: a.clone(),
                page_num,
                content_type: None,
            })
            .collect(),
        vec![Some((1, 10)); 2],
    );
    app.current_folder = Some(a.clone());
    app.pdf_current_password = Some("mounted-session".into());
    open_candidate(&mut app, &b, None);
    assert_eq!(
        app.pdf_enumerate_pending
            .as_ref()
            .unwrap()
            .1
            .as_ref()
            .unwrap()
            .origin,
        PdfPasswordOrigin::Session
    );
    fail_candidate(&mut app, &b);
    assert!(app.pdf_password_error.is_none());
    assert_eq!(app.current_folder.as_deref(), Some(a.as_path()));
    assert!(app.pdf_current_password.as_deref() == Some("mounted-session"));
    assert!(
        app.folder_grid_request_for_test(1)
            .unwrap()
            .pdf_credential
            .resolve()
            .as_deref()
            == Some("mounted-session")
    );
    assert!(app.cancel_pdf_password_dialog_request());
    assert!(app.pdf_current_password.as_deref() == Some("mounted-session"));
    assert!(
        app.folder_grid_request_for_test(1)
            .unwrap()
            .pdf_credential
            .resolve()
            .as_deref()
            == Some("mounted-session")
    );
}

#[cfg(windows)]
#[test]
fn pdf_password_1244_saved_failure_preserves_all_saved_credentials() {
    for entered in [false, true] {
        let mut app = phase_c_support::setup_app();
        let a = app.tmp.path().join("a.pdf");
        let b = app.tmp.path().join("b.pdf");
        std::fs::write(&b, b"%PDF-1.4\n").unwrap();
        let _pool = crate::pdf_loader::TestPdfEnumeratePool::new(&b);
        app.current_folder = Some(a.clone());
        app.pdf_current_password = Some("mounted-session".into());
        app.pdf_passwords.set(&a, "saved-a");
        app.pdf_passwords.set(&b, "saved-b");
        open_candidate(&mut app, &b, entered.then(|| "entered-b".into()));
        assert_eq!(
            app.pdf_enumerate_pending
                .as_ref()
                .unwrap()
                .1
                .as_ref()
                .unwrap()
                .origin,
            if entered {
                PdfPasswordOrigin::Entered { save: false }
            } else {
                PdfPasswordOrigin::Saved
            }
        );
        fail_candidate(&mut app, &b);
        assert!(app.pdf_password_error.is_some());
        assert!(app.pdf_current_password.as_deref() == Some("mounted-session"));
        assert!(app.pdf_passwords.get(&a).as_deref() == Some("saved-a"));
        assert!(app.pdf_passwords.get(&b).as_deref() == Some("saved-b"));
    }
}

#[test]
fn pdf_password_1244_direct_retry_defers_password_and_save_until_adoption() {
    for save in [false, true] {
        let mut app = phase_c_support::setup_app();
        let a = app.tmp.path().join("a.pdf");
        let b = app.tmp.path().join("b.pdf");
        std::fs::write(&b, b"%PDF-1.4\n").unwrap();
        let _pool = crate::pdf_loader::TestPdfEnumeratePool::new(&b);
        app.current_folder = Some(a.clone());
        app.pdf_current_password = Some("mounted-session".into());
        open_candidate(&mut app, &b, None);
        fail_candidate(&mut app, &b);
        assert!(matches!(
            app.pdf_password_request.as_ref().unwrap().owner,
            PdfPasswordRequestOwner::Direct(_)
        ));
        assert!(app.retry_pdf_password_dialog_request("entered-b".into(), save));
        assert!(app.pdf_current_password.as_deref() == Some("mounted-session"));
        assert!(
            matches!(app.pdf_enumerate_pending.as_ref().unwrap().1.as_ref().unwrap().origin, PdfPasswordOrigin::Entered { save: actual } if actual == save)
        );
        assert!(app.top_level_grid_view.open_path_classification().is_none());
        assert_eq!(
            app.pdf_enumerate_pending
                .as_ref()
                .unwrap()
                .1
                .as_ref()
                .unwrap()
                .origin,
            PdfPasswordOrigin::Entered { save }
        );
        fail_candidate(&mut app, &b);
        assert!(app.pdf_password_error.is_some());
        assert!(app.pdf_current_password.as_deref() == Some("mounted-session"));
        assert!(app.cancel_pdf_password_dialog_request());
        assert_eq!(app.current_folder.as_deref(), Some(a.as_path()));
        assert!(app.pdf_current_password.as_deref() == Some("mounted-session"));
    }
}

#[test]
fn pdf_password_1244_warm_verification_clears_its_own_rejected_password() {
    let mut app = phase_c_support::setup_app();
    let b = app.tmp.path().join("b.pdf");
    std::fs::write(&b, b"%PDF-1.4\n").unwrap();
    let _pool = crate::pdf_loader::TestPdfEnumeratePool::new(&b);
    app.pdf_current_password = Some("previous-session".into());
    app.settings.follow_document_reading_direction = false;
    app.settings.auto_fullscreen_zip_pdf = false;
    assert!(matches!(
        app.load_pdf_as_folder_with_prepared_pages_and_restore(
            b.clone(),
            None,
            OpenRequestOwner::Navigation,
            Some(crate::app::PdfOpenPassword::entered(
                "warm-password".into(),
                false
            )),
            None,
            StartupListIntent::ExplicitList,
            None,
            Some(OpenPathKind::PdfFile(PdfFileOpenProof {
                warm: Some((2, 1, 10)),
                want_direction: false,
            })),
        ),
        FolderOpenOutcome::Loaded
    ));
    assert!(matches!(
        app.pdf_enumerate_pending.as_ref().unwrap().5,
        PdfOpenPhase::CommittedVerification { .. }
    ));
    assert!(app.pdf_current_password.as_deref() == Some("warm-password"));
    fail_candidate(&mut app, &b);
    assert!(app.pdf_current_password.is_none());
    assert!(app.pdf_password_error.is_some());
    assert!(matches!(
        app.pdf_password_request.as_ref().unwrap().owner,
        PdfPasswordRequestOwner::Legacy(_)
    ));
    assert!(app.retry_pdf_password_dialog_request("legacy-retry".into(), false));
    assert!(app.pdf_current_password.is_none());
    assert!(app.top_level_grid_view.open_path_classification().is_none());
    assert_eq!(
        app.pdf_enumerate_pending
            .as_ref()
            .unwrap()
            .1
            .as_ref()
            .unwrap()
            .origin,
        PdfPasswordOrigin::Entered { save: false }
    );
}

#[test]
fn pdf_password_1244_attempt_debug_redacts_the_value() {
    let password = PdfOpenPassword {
        value: "private-password".into(),
        origin: PdfPasswordOrigin::Entered { save: false },
    };
    let rendered = format!("{password:?}");
    assert!(!rendered.contains("private-password"));
    assert!(rendered.contains("Entered"));
}

#[test]
fn pdf_password_1244_absent_attempt_does_not_report_invalid_password() {
    let mut app = phase_c_support::setup_app();
    let b = app.tmp.path().join("without-session.pdf");
    std::fs::write(&b, b"%PDF-1.4\n").unwrap();
    let _pool = crate::pdf_loader::TestPdfEnumeratePool::new(&b);
    app.pdf_current_password = None;
    open_candidate(&mut app, &b, None);
    assert!(app.pdf_enumerate_pending.as_ref().unwrap().1.is_none());
    fail_candidate(&mut app, &b);
    assert!(app.pdf_password_error.is_none());
}

#[cfg(windows)]
#[test]
fn pdf_password_1244_successful_retry_adopts_and_saves_only_after_success() {
    for save in [false, true] {
        let mut app = phase_c_support::setup_app();
        let a = app.tmp.path().join("a.pdf");
        let b = app.tmp.path().join("b.pdf");
        std::fs::write(&b, b"%PDF-1.4\n").unwrap();
        let _pool = crate::pdf_loader::TestPdfEnumeratePool::new(&b);
        app.current_folder = Some(a);
        app.pdf_current_password = Some("session-a".into());
        assert_eq!(crate::data_dir::get(), app.tmp.path());
        app.pdf_passwords.set(&b, "old-b");
        app.pdf_passwords.save();
        open_candidate(&mut app, &b, None);
        assert!(app.pdf_enumerate_pending.as_ref().unwrap().1.as_deref() == Some("old-b"));
        fail_candidate(&mut app, &b);
        assert!(app.pdf_password_error.is_some());
        assert!(app.retry_pdf_password_dialog_request("session-b".into(), save));
        assert!(app.pdf_current_password.as_deref() == Some("session-a"));
        assert!(app.pdf_enumerate_pending.as_ref().unwrap().1.as_deref() == Some("session-b"));
        assert!(app.pdf_passwords.get(&b).as_deref() == Some("old-b"));
        app.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
            crate::pdf_loader::completed_enumerate_handle_for_test(
                &b,
                Ok(vec![
                    crate::pdf_loader::PdfPageEntry {
                        page_num: 0,
                        mtime: 1,
                        file_size: 10,
                    },
                    crate::pdf_loader::PdfPageEntry {
                        page_num: 1,
                        mtime: 1,
                        file_size: 10,
                    },
                ]),
            );
        app.poll_pdf_enumerate();
        assert_eq!(app.current_folder.as_deref(), Some(b.as_path()));
        assert!(app.pdf_current_password.as_deref() == Some("session-b"));
        assert!(app.pdf_password_request.is_none());
        app.finish_page_identity_preparation_for_test();
        assert_eq!(app.pdf_passwords.get(&b).is_some(), save);
        let restarted = crate::pdf_passwords::PdfPasswordStore::load();
        if save {
            assert!(restarted.get(&b).as_deref() == Some("session-b"));
        } else {
            assert!(restarted.get(&b).is_none());
        }
        assert!(
            app.folder_grid_request_for_test(1)
                .unwrap()
                .pdf_credential
                .resolve()
                .as_deref()
                == Some("session-b")
        );
        // Build the parent's PDF tile after leaving the document scope.
        app.current_folder = b.parent().map(Path::to_path_buf);
        app.install_new_items(vec![GridItem::PdfFile(b.clone())], vec![Some((1, 10))]);
        assert!(
            app.folder_grid_request_for_test(0)
                .unwrap()
                .pdf_credential
                .resolve()
                .as_deref()
                == Some("session-b")
        );
    }
}

#[test]
fn pdf_password_1244_session_fallback_can_open_another_pdf_without_a_prompt() {
    let mut app = phase_c_support::setup_app();
    let a = app.tmp.path().join("a.pdf");
    let b = app.tmp.path().join("same-password.pdf");
    std::fs::write(&b, b"%PDF-1.4\n").unwrap();
    let _pool = crate::pdf_loader::TestPdfEnumeratePool::new(&b);
    app.current_folder = Some(a);
    app.pdf_current_password = Some("shared-session".into());
    open_candidate(&mut app, &b, None);
    app.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
        crate::pdf_loader::completed_enumerate_handle_for_test(
            &b,
            Ok(vec![crate::pdf_loader::PdfPageEntry {
                page_num: 0,
                mtime: 1,
                file_size: 10,
            }]),
        );
    app.poll_pdf_enumerate();
    assert!(app.pdf_password_request.is_none());
    assert_eq!(app.current_folder.as_deref(), Some(b.as_path()));
    assert!(app.pdf_current_password.as_deref() == Some("shared-session"));
}

#[cfg(windows)]
#[test]
fn pdf_password_1244_cancel_reopen_and_repeated_entries_preserve_saved_value() {
    let mut app = phase_c_support::setup_app();
    let a = app.tmp.path().join("a.pdf");
    let b = app.tmp.path().join("stale.pdf");
    std::fs::write(&b, b"%PDF-1.4\n").unwrap();
    let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&b);
    app.current_folder = Some(a);
    app.pdf_current_password = Some("mounted-session".into());
    app.pdf_passwords.set(&b, "saved-b");
    open_candidate(&mut app, &b, None);
    let first = pool.take();
    fail_candidate(&mut app, &b);
    assert!(app.pdf_password_error.is_some());
    assert!(app.cancel_pdf_password_dialog_request());
    assert!(app.pdf_current_password.as_deref() == Some("mounted-session"));
    assert!(app.pdf_passwords.get(&b).as_deref() == Some("saved-b"));
    open_candidate(&mut app, &b, None);
    let reopened = pool.take();
    assert!(app.pdf_enumerate_pending.as_ref().unwrap().1.as_deref() == Some("saved-b"));
    fail_candidate(&mut app, &b);
    assert!(app.pdf_enumerate_pending.is_none());
    for entered in ["wrong-first", "wrong-second"] {
        assert!(app.retry_pdf_password_dialog_request(entered.into(), false));
        let attempt = pool.take();
        assert!(app.pdf_enumerate_pending.as_ref().unwrap().1.as_deref() == Some(entered));
        fail_candidate(&mut app, &b);
        assert!(app.pdf_enumerate_pending.is_none());
        assert!(app.pdf_password_request.is_some());
        assert!(app.pdf_passwords.get(&b).as_deref() == Some("saved-b"));
        app.poll_pdf_enumerate();
        assert!(app.pdf_enumerate_pending.is_none());
        drop(attempt);
    }
    drop((first, reopened));
}

#[cfg(windows)]
#[test]
fn pdf_password_1244_late_failure_cannot_remove_new_saved_value() {
    let mut app = phase_c_support::setup_app();
    let b = app.tmp.path().join("late.pdf");
    std::fs::write(&b, b"%PDF-1.4\n").unwrap();
    let _pool = crate::pdf_loader::TestPdfEnumeratePool::new(&b);
    app.pdf_passwords.set(&b, "old-b");
    open_candidate(&mut app, &b, None);
    // Another context saves a new credential while the old request is in flight.
    app.pdf_passwords.set(&b, "new-b");
    app.pdf_passwords.save();
    fail_candidate(&mut app, &b);
    assert!(app.pdf_passwords.get(&b).as_deref() == Some("new-b"));
    assert!(
        crate::pdf_passwords::PdfPasswordStore::load()
            .get(&b)
            .as_deref()
            == Some("new-b")
    );
}

#[test]
fn pdf_password_1244_legacy_retry_keeps_modal_admission_and_discards_save() {
    let mut app = phase_c_support::setup_app();
    let path = app.tmp.path().join("legacy.pdf");
    app.pdf_password_request = Some(PdfPasswordRequest::legacy(path));
    app.epub_convert = Some(
        crate::ui_dialogs::epub_convert::EpubConvertState::completed_for_test(
            app.tmp.path().join("other.epub"),
            OpenRequestOwner::Navigation,
            crate::epub_cache::PublishOutcome::Published,
            app.top_level_grid_view.generation(),
            app.smart_folder_transition_sequence,
            StartupListIntent::ExplicitList,
        ),
    );
    assert!(!app.retry_pdf_password_dialog_request("entered".into(), true));
    assert!(app.pdf_enumerate_pending.is_none());
    assert!(app.epub_convert.is_some());
}

#[cfg(windows)]
#[test]
fn pdf_password_1244_session_reload_and_late_success_keep_saved_values() {
    for late in [false, true] {
        let mut app = phase_c_support::setup_app();
        let path = app.tmp.path().join("success.pdf");
        std::fs::write(&path, b"%PDF-1.4\n").unwrap();
        let _pool = crate::pdf_loader::TestPdfEnumeratePool::new(&path);
        app.pdf_passwords.set(&path, "saved-first");
        if !late {
            app.current_folder = Some(path.clone());
            app.pdf_current_password = Some("valid-session".into());
        }
        open_candidate(&mut app, &path, None);
        if late {
            app.pdf_passwords.set(&path, "saved-later");
        }
        app.pdf_passwords.save();
        app.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
            crate::pdf_loader::completed_enumerate_handle_for_test(
                &path,
                Ok(vec![crate::pdf_loader::PdfPageEntry {
                    page_num: 0,
                    mtime: 1,
                    file_size: 10,
                }]),
            );
        app.poll_pdf_enumerate();
        app.finish_page_identity_preparation_for_test();
        let expected = if late { "saved-later" } else { "saved-first" };
        assert!(app.pdf_passwords.get(&path).as_deref() == Some(expected));
        assert!(
            crate::pdf_passwords::PdfPasswordStore::load()
                .get(&path)
                .as_deref()
                == Some(expected)
        );
    }
}

#[cfg(windows)]
#[test]
fn pdf_password_1244_retained_warm_verifier_keeps_entered_save_choice() {
    for save in [false, true] {
        let mut app = phase_c_support::setup_app();
        let a = app.tmp.path().join("warm-input.pdf");
        let b = app.tmp.path().join("failed-candidate.pdf");
        std::fs::write(&a, b"%PDF-1.4\n").unwrap();
        std::fs::write(&b, b"%PDF-1.4\n").unwrap();
        let _a_pool = crate::pdf_loader::TestPdfEnumeratePool::new(&a);
        let _b_pool = crate::pdf_loader::TestPdfEnumeratePool::new(&b);
        app.settings.follow_document_reading_direction = false;
        app.settings.auto_fullscreen_zip_pdf = false;
        app.pdf_passwords.set(&a, "old-value");
        assert!(matches!(
            app.load_pdf_as_folder_with_prepared_pages_and_restore(
                a.clone(),
                None,
                OpenRequestOwner::Navigation,
                Some(PdfOpenPassword::entered("new-value".into(), save)),
                None,
                StartupListIntent::ExplicitList,
                None,
                Some(OpenPathKind::PdfFile(PdfFileOpenProof {
                    warm: Some((2, 1, 10)),
                    want_direction: false
                })),
            ),
            FolderOpenOutcome::Loaded
        ));
        app.finish_page_identity_preparation_for_test();
        assert!(matches!(
            app.pdf_enumerate_pending.as_ref().unwrap().5,
            PdfOpenPhase::CommittedVerification { .. }
        ));
        open_candidate(&mut app, &b, None);
        app.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
            crate::pdf_loader::completed_enumerate_result_handle(
                &b,
                Err(std::io::Error::other("candidate failed")),
            );
        app.poll_pdf_enumerate();
        let pending = app.pdf_enumerate_pending.as_deref_mut().unwrap();
        assert!(pending.0 == a);
        assert!(matches!(pending.1.as_ref().unwrap().origin,
            PdfPasswordOrigin::Entered { save: actual } if actual == save));
        pending.2 = crate::pdf_loader::completed_enumerate_handle_for_test(
            &a,
            Ok((0..2)
                .map(|page_num| crate::pdf_loader::PdfPageEntry {
                    page_num,
                    mtime: 1,
                    file_size: 10,
                })
                .collect()),
        );
        app.poll_pdf_enumerate();
        if save {
            assert!(
                app.pdf_passwords.get(&a).as_deref() == Some("new-value"),
                "saved input missing"
            );
        } else {
            assert!(app.pdf_passwords.get(&a).is_none());
        }
    }
}

#[cfg(windows)]
#[test]
fn pdf_password_1244_retired_input_cannot_save_on_later_same_path_success() {
    let mut app = phase_c_support::setup_app();
    let path = app.tmp.path().join("retired.pdf");
    std::fs::write(&path, b"%PDF-1.4\n").unwrap();
    let _pool = crate::pdf_loader::TestPdfEnumeratePool::new(&path);
    open_candidate(&mut app, &path, None);
    fail_candidate(&mut app, &path);
    assert!(app.retry_pdf_password_dialog_request("retired-input".into(), true));
    app.pdf_enumerate_pending
        .as_ref()
        .unwrap()
        .2
        .cancel
        .store(true, Ordering::Relaxed);
    app.poll_pdf_enumerate();
    open_candidate(&mut app, &path, None);
    assert!(
        !app.pdf_enumerate_pending
            .as_ref()
            .unwrap()
            .1
            .as_ref()
            .is_some_and(|password| matches!(password.origin, PdfPasswordOrigin::Entered { .. }))
    );
    app.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
        crate::pdf_loader::completed_enumerate_handle_for_test(
            &path,
            Ok(vec![crate::pdf_loader::PdfPageEntry {
                page_num: 0,
                mtime: 1,
                file_size: 10,
            }]),
        );
    app.poll_pdf_enumerate();
    app.finish_page_identity_preparation_for_test();
    assert!(app.pdf_passwords.get(&path).is_none());
}

#[cfg(windows)]
#[test]
fn pdf_password_1244_reopening_the_same_pdf_while_checking_keeps_the_typed_value() {
    for save in [false, true] {
        let mut app = phase_c_support::setup_app();
        let path = app.tmp.path().join("twice.pdf");
        let other = app.tmp.path().join("other.pdf");
        std::fs::write(&path, b"%PDF-1.4\n").unwrap();
        std::fs::write(&other, b"%PDF-1.4\n").unwrap();
        let _pool = crate::pdf_loader::TestPdfEnumeratePool::new(&path);
        let _other_pool = crate::pdf_loader::TestPdfEnumeratePool::new(&other);
        app.pdf_current_password = Some("source-session".into());
        open_candidate(&mut app, &path, None);
        fail_candidate(&mut app, &path);
        assert!(app.retry_pdf_password_dialog_request("typed".into(), save));
        // The list has not changed yet, so the same row can be opened again.
        open_candidate(&mut app, &path, None);
        {
            let pending = app.pdf_enumerate_pending.as_ref().unwrap();
            let password = pending.1.as_ref().unwrap();
            assert!(password.value == "typed");
            assert_eq!(password.origin, PdfPasswordOrigin::Entered { save });
        }
        app.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
            crate::pdf_loader::completed_enumerate_handle_for_test(
                &path,
                Ok(vec![crate::pdf_loader::PdfPageEntry {
                    page_num: 0,
                    mtime: 1,
                    file_size: 10,
                }]),
            );
        app.poll_pdf_enumerate();
        app.finish_page_identity_preparation_for_test();
        assert!(app.pdf_current_password.as_deref() == Some("typed"));
        assert_eq!(app.pdf_passwords.get(&path).is_some(), save);

        // Another PDF opened during the check must not inherit the input.
        assert!(app.pdf_enumerate_pending.is_none());
        app.pdf_passwords.remove(&path);
        app.pdf_current_password = Some("source-session".into());
        app.current_folder = Some(app.tmp.path().to_path_buf());
        open_candidate(&mut app, &path, Some("typed".into()));
        open_candidate(&mut app, &other, None);
        let pending = app.pdf_enumerate_pending.as_ref().unwrap();
        assert!(pending.0 == other);
        assert!(
            !pending.1.as_ref().is_some_and(|password| matches!(
                password.origin,
                PdfPasswordOrigin::Entered { .. }
            ))
        );
    }
}
