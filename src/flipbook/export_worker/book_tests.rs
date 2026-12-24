//! Fake encoders exercise publication and owner delivery without GPU/FFmpeg.
use super::*;
use crate::book_export::BookExportTarget;
use crate::depth_export::DepthExportSummary;
use std::sync::{atomic::Ordering, mpsc};

fn target(
    root: PathBuf,
) -> (
    BookExportTarget,
    mpsc::Receiver<Result<crate::books::BookOpResult, String>>,
) {
    std::fs::create_dir_all(crate::books::book_folder(&root, "out")).unwrap();
    let (tx, rx) = mpsc::channel();
    (
        BookExportTarget {
            root,
            name: "out".into(),
            tx,
        },
        rx,
    )
}

fn no_staging(data: &Path) {
    assert!(std::fs::read_dir(data).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("flipbook-export-")
    }));
}

fn encoded(path: &Path) -> Result<(PathBuf, bool), ExportFailure> {
    std::fs::write(path, b"encoded flipbook").unwrap();
    Ok((path.to_owned(), false))
}

#[test]
fn flipbook_book_export_numbers_final_path_preserves_same_book_frames_and_recipe_absence() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let (target, _) = target(temp.path().join("books"));
    let folder = crate::books::book_folder(&target.root, &target.name);
    let frames = [folder.join("0001_frame.png"), folder.join("0002_frame.png")];
    for frame in &frames {
        std::fs::write(frame, b"original").unwrap();
    }
    let append = encode_book(
        &data,
        &target,
        "result.gif",
        ExportFormat::Gif,
        &AtomicBool::new(false),
        |path| {
            assert!(
                crate::loop_anim::store::read_recipe(&data, path)
                    .unwrap()
                    .is_none()
            );
            encoded(path)
        },
    )
    .unwrap();
    let final_path = folder.join("0003_result.gif");
    assert_eq!(append.first_path.as_ref(), Some(&final_path));
    assert!(append.undo_files.is_none());
    assert!(append.edit_copies.is_empty());
    assert!(append.semantic_copies.is_empty());
    assert_eq!(std::fs::read(&final_path).unwrap(), b"encoded flipbook");
    assert!(
        crate::loop_anim::store::read_recipe(&data, &final_path)
            .unwrap()
            .is_none()
    );
    for frame in frames {
        assert_eq!(std::fs::read(frame).unwrap(), b"original");
    }
    no_staging(&data);
}

#[test]
fn flipbook_book_export_cancel_and_encode_failure_preserve_original_and_clean_staging() {
    for case in 0..3 {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        std::fs::create_dir(&data).unwrap();
        let (target, _) = target(temp.path().join("books"));
        let folder = crate::books::book_folder(&target.root, &target.name);
        let original = folder.join("0001_result.gif");
        std::fs::write(&original, b"original").unwrap();
        let cancel = AtomicBool::new(case == 0);
        let result = encode_book(
            &data,
            &target,
            "result.gif",
            ExportFormat::Gif,
            &cancel,
            |path| {
                if case == 2 {
                    return Err(ExportFailure::Failed("fake encoder failure".into()));
                }
                let result = encoded(path);
                cancel.store(true, Ordering::Relaxed);
                result
            },
        );
        assert!(matches!(result, Err(ExportFailure::Cancelled)) == (case != 2));
        assert!(result.is_err());
        assert_eq!(std::fs::read(original).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1);
        no_staging(&data);
    }
}

#[test]
fn flipbook_book_export_placement_failure_preserves_book_and_cleans_staging() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let (target, _) = target(temp.path().join("books"));
    let folder = crate::books::book_folder(&target.root, &target.name);
    std::fs::remove_dir(&folder).unwrap();
    std::fs::write(&folder, b"original blocking file").unwrap();
    let result = encode_book(
        &data,
        &target,
        "result.gif",
        ExportFormat::Gif,
        &AtomicBool::new(false),
        encoded,
    );
    assert!(matches!(result, Err(ExportFailure::Failed(_))));
    assert_eq!(std::fs::read(folder).unwrap(), b"original blocking file");
    no_staging(&data);
}

#[test]
fn flipbook_book_export_late_cancel_keeps_commit_and_delivers_only_through_owner() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let (target, book_rx) = target(temp.path().join("books"));
    let cancel = AtomicBool::new(false);
    let terminal = finish_book_export(&target, || {
        let append = encode_book(
            &data,
            &target,
            "result.gif",
            ExportFormat::Gif,
            &cancel,
            encoded,
        )
        .unwrap();
        let output = append.first_path.clone().unwrap();
        cancel.store(true, Ordering::Relaxed);
        (
            Some(append),
            FlipbookExportOutcome::Published(DepthExportSummary {
                output,
                bytes: Some(16),
                skipped: false,
            }),
        )
    });
    let FlipbookExportOutcome::BookOwned { rx } = terminal else {
        panic!("missing owner");
    };
    assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    let crate::books::BookOpResult::FlipbookExport {
        append,
        outcome,
        applied,
    } = book_rx.recv().unwrap().unwrap()
    else {
        panic!("wrong result");
    };
    let FlipbookExportOutcome::Published(summary) = outcome else {
        panic!("commit lost");
    };
    assert!(append.is_some());
    assert!(summary.output.exists());
    applied
        .send(FlipbookExportOutcome::BookApplied {
            summary: Some(summary),
            notice: "done".into(),
        })
        .unwrap_or_else(|_| panic!("delivery failed"));
    assert!(matches!(
        rx.recv().unwrap(),
        FlipbookExportOutcome::BookApplied {
            summary: Some(_),
            ..
        }
    ));
    assert!(matches!(book_rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    no_staging(&data);
}

#[test]
fn flipbook_book_export_panic_cleans_staging_and_delivers_failure_to_book_owner() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let (target, book_rx) = target(temp.path().join("books"));
    let terminal = finish_book_export(&target, || {
        let _ = encode_book(
            &data,
            &target,
            "result.gif",
            ExportFormat::Gif,
            &AtomicBool::new(false),
            |_| panic!("fake encoder panic"),
        );
        unreachable!()
    });
    assert!(matches!(terminal, FlipbookExportOutcome::BookOwned { .. }));
    assert!(matches!(
        book_rx.recv().unwrap().unwrap(),
        crate::books::BookOpResult::FlipbookExport {
            append: None,
            outcome: FlipbookExportOutcome::Failed(_),
            ..
        }
    ));
    no_staging(&data);
}
