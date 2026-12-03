//! Mounted container rating cache and one-shot read ownership. No I/O in snapshot reads.
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

use eframe::egui;

use super::App;

pub(crate) type ReadResult = Result<u8, String>;

#[derive(Debug, Default)]
pub(crate) enum ContainerRatingState {
    #[default]
    Empty,
    Reading {
        key: String,
        rx: Receiver<ReadResult>,
    },
    Ready {
        key: String,
        stars: u8,
    },
    Failed {
        key: String,
    },
}

impl ContainerRatingState {
    pub(crate) fn ready_for(&self, requested: &str) -> Option<u8> {
        match self {
            Self::Ready { key, stars } if key == requested => Some(*stars),
            _ => None,
        }
    }

    /// Forks copy only settled values; a receiver always stays with its original owner.
    #[cfg(windows)]
    pub(crate) fn clone_ready(&self) -> Self {
        match self {
            Self::Ready { key, stars } => Self::Ready {
                key: key.clone(),
                stars: *stars,
            },
            _ => Self::Empty,
        }
    }
}

/// Both real and fake workers publish the result before waking its ROOT collector.
fn complete_read(tx: Sender<ReadResult>, result: ReadResult, ctx: &egui::Context) -> bool {
    let sent = tx.send(result).is_ok();
    ctx.request_repaint_of(egui::ViewportId::ROOT);
    sent
}

fn start_read(
    path: PathBuf,
    key: String,
    tx: Sender<ReadResult>,
    ctx: egui::Context,
) -> Result<(), String> {
    #[cfg(test)]
    if let Some(hook) = tests::READ_HOOK.with(|hook| hook.borrow().clone()) {
        return hook
            .send(tests::ReadRequest { path, key, tx, ctx })
            .map_err(|error| error.to_string());
    }
    std::thread::Builder::new()
        .name("container-rating".into())
        .spawn(move || {
            let result = crate::rating_db::RatingDb::open_readonly(path)
                .and_then(|db| db.get_result(&key))
                .map_err(|error| error.to_string());
            complete_read(tx, result, &ctx);
        })
        .map(|_| ())
        .map_err(|error| error.to_string())
}

impl App {
    /// Called only for the main context or the actively displayed independent viewer.
    pub(crate) fn poll_container_rating(&mut self, ctx: &egui::Context) {
        let Some((key, _)) = self.current_container_rating_key_and_source() else {
            if matches!(
                self.container_rating_state,
                ContainerRatingState::Reading { .. }
            ) {
                self.container_rating_state = ContainerRatingState::Empty;
            }
            return;
        };
        if self.rating_session_value_for_key(&key).is_some() {
            return;
        }
        match &self.container_rating_state {
            ContainerRatingState::Ready { key: owner, .. }
            | ContainerRatingState::Failed { key: owner }
                if owner == &key =>
            {
                return;
            }
            ContainerRatingState::Reading { key: owner, rx } if owner == &key => {
                let result = match rx.try_recv() {
                    Ok(result) => result,
                    Err(TryRecvError::Empty) => return,
                    Err(TryRecvError::Disconnected) => Err("worker disconnected".into()),
                };
                self.finish_container_rating_read(key, result);
                return;
            }
            _ => {}
        }
        // Discard the old receiver before starting even a same-key reload.
        self.container_rating_state = ContainerRatingState::Empty;
        let Some(path) = self.rating_db.as_ref().and_then(|db| db.connection_path()) else {
            self.finish_container_rating_read(key, Err("rating DB connection unavailable".into()));
            return;
        };
        let (tx, rx) = mpsc::channel();
        match start_read(path, key.clone(), tx, ctx.clone()) {
            Ok(()) => self.container_rating_state = ContainerRatingState::Reading { key, rx },
            Err(error) => self.finish_container_rating_read(key, Err(error)),
        }
    }

    fn finish_container_rating_read(&mut self, key: String, result: ReadResult) {
        self.container_rating_state = match result {
            Ok(stars) => ContainerRatingState::Ready { key, stars },
            Err(error) => {
                crate::logger::log(format!("[container-rating] read failed key={key}: {error}"));
                ContainerRatingState::Failed { key }
            }
        };
    }

    #[cfg(test)]
    pub(crate) fn set_container_rating_for_test(&mut self, stars: Option<u8>) {
        self.container_rating_state = match stars {
            Some(stars) => ContainerRatingState::Ready {
                key: self
                    .physical_container_rating_key()
                    .expect("rating fixture needs a physical key")
                    .key,
                stars,
            },
            None => ContainerRatingState::Empty,
        };
    }

    #[cfg(test)]
    pub(crate) fn container_rating_stars_for_test(&self) -> Option<u8> {
        match &self.container_rating_state {
            ContainerRatingState::Ready { stars, .. } => Some(*stars),
            _ => None,
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
