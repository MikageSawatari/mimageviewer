//! The App's search service lifecycle; intentional import stops remain owned.
use super::*;

#[derive(Default)]
enum Current {
    #[default]
    None,
    Running {
        service: TagViewSearchService,
    },
    Failed(String),
}

#[derive(Default)]
pub(crate) struct TagViewSearchOwner {
    current: Current,
    retired: Vec<TagViewSearchService>,
}

impl TagViewSearchOwner {
    fn observe_crash(&mut self) {
        if matches!(&self.current, Current::Running { service }
            if service.shutdown_requested() || service.is_finished())
        {
            self.current = Current::Failed("タグ検索 worker が異常終了しました".into());
            crate::logger::log("tag view search worker exited unexpectedly");
        }
    }

    pub(crate) fn submit(
        &mut self,
        data_dir: PathBuf,
        query: String,
        kind_filter: TagViewKindFilter,
        settings: crate::settings::Settings,
        context: Option<Arc<crate::auto_tags::AutoTagReadContext>>,
    ) -> Result<TagViewPending, String> {
        self.observe_crash();
        if matches!(self.current, Current::None) {
            self.current = match TagViewSearchService::new() {
                Ok(service) => Current::Running { service },
                Err(error) => Current::Failed(error.to_string()),
            };
        }
        let submitted = match &self.current {
            Current::Running { service } => {
                service.submit(data_dir, query, kind_filter, settings, context)
            }
            Current::Failed(error) => Err(error.clone()),
            Current::None => unreachable!("search service was initialized"),
        };
        if let Err(error) = &submitted {
            self.current = Current::Failed(error.clone());
        }
        submitted
    }

    pub(crate) fn request_disconnected(&mut self) {
        self.observe_crash();
        if !matches!(self.current, Current::Failed(_)) {
            self.current = Current::Failed("current request disconnected".into());
        }
    }

    /// Returns busy until every intentionally retired reader has closed SQLite.
    pub(crate) fn retire_for_import(&mut self, pending: &mut Option<TagViewPending>) -> bool {
        self.observe_crash();
        if let Some(pending) = pending.take() {
            pending.cancel();
        }
        if matches!(self.current, Current::Running { .. }) {
            let Current::Running { service } = std::mem::take(&mut self.current) else {
                unreachable!()
            };
            service.shutdown();
            self.retired.push(service);
        }
        self.retired.retain(|service| !service.is_finished());
        !self.retired.is_empty()
    }

    /// App shutdown is intentional and must not publish a crash. UI never joins.
    pub(crate) fn shutdown_all(&mut self) {
        if let Current::Running { service } = &self.current {
            service.shutdown();
        }
        for service in &self.retired {
            service.shutdown();
        }
        #[cfg(test)]
        {
            let mut panicked = false;
            if let Current::Running { service } = &mut self.current {
                panicked |= !service.join_for_test();
            }
            for service in &mut self.retired {
                panicked |= !service.join_for_test();
            }
            // All connections are closed before this assertion. While another
            // assertion is unwinding, keep its failure instead of double panic.
            assert!(
                !panicked || std::thread::panicking(),
                "tag view worker panicked during test teardown"
            );
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(service: Result<TagViewSearchService, String>) -> Self {
        Self {
            current: match service {
                Ok(service) => Current::Running { service },
                Err(error) => Current::Failed(error),
            },
            retired: Vec::new(),
        }
    }

    // Test snapshots deliberately do not observe exits, so tests can exercise
    // the first production observation at submit/import rather than in a probe.
    #[cfg(test)]
    pub(crate) fn service_for_test(&self) -> Option<&TagViewSearchService> {
        match &self.current {
            Current::Running { service } => Some(service),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn failure_for_test(&self) -> Option<&str> {
        match &self.current {
            Current::Failed(error) => Some(error),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn is_none_for_test(&self) -> bool {
        matches!(self.current, Current::None)
    }

    #[cfg(test)]
    pub(crate) fn retired_for_test(&self) -> &[TagViewSearchService] {
        &self.retired
    }

    #[cfg(test)]
    pub(crate) fn take_completion_for_test(&mut self) -> mpsc::Receiver<()> {
        self.observe_crash();
        match &mut self.current {
            Current::Running { service } => service.take_completion_for_test(),
            _ => panic!("a running test service is required"),
        }
    }
}
