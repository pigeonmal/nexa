use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
};

use nexa_dev_protocol::TargetPlatform;
use nexa_ir::localization::{BodyTextCache, extract_with_cache};

use super::localization::Catalog;

type Modules = Vec<(TargetPlatform, Arc<nexa_ir::Module>)>;

#[derive(Default)]
struct Work {
    pending: Option<Modules>,
    closing: bool,
}

/// Keeps the source catalog current without holding up a native reload.
pub(super) struct DevCatalogSync {
    queue: Arc<(Mutex<Work>, Condvar)>,
    worker: Option<JoinHandle<()>>,
}

impl DevCatalogSync {
    pub(super) fn start(root: PathBuf) -> Result<Self, String> {
        let queue = Arc::new((Mutex::new(Work::default()), Condvar::new()));
        let mailbox = Arc::clone(&queue);
        let worker = thread::Builder::new()
            .name("nexa-dev-localization".to_owned())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                let (lock, ready) = &*mailbox;
                let mut caches = HashMap::<TargetPlatform, BodyTextCache>::new();
                loop {
                    let modules = {
                        let Ok(work) = lock.lock() else { break };
                        let Ok(mut work) =
                            ready.wait_while(work, |work| work.pending.is_none() && !work.closing)
                        else {
                            break;
                        };
                        let Some(modules) = work.pending.take() else {
                            break;
                        };
                        modules
                    };
                    let entries = modules.into_iter().map(|(target, module)| {
                        extract_with_cache(&module, Some(caches.entry(target).or_default()))
                    });
                    if let Err(error) = Catalog::synchronize_entries(&root, entries) {
                        eprintln!("Nexa localization: {error}");
                    }
                }
            })
            .map_err(|error| format!("cannot start Nexa localization worker: {error}"))?;
        Ok(Self {
            queue,
            worker: Some(worker),
        })
    }

    pub(super) fn synchronize(&self, modules: Modules) {
        let (lock, ready) = &*self.queue;
        if let Ok(mut work) = lock.lock() {
            work.pending = Some(modules);
            ready.notify_one();
        }
    }
}

impl Drop for DevCatalogSync {
    fn drop(&mut self) {
        let (lock, ready) = &*self.queue;
        if let Ok(mut work) = lock.lock() {
            work.closing = true;
            ready.notify_one();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
