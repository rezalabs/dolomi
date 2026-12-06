use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;

use crate::auth::AuthService;
use crate::config::Config;
use crate::runtime::{ContainerDto, ContainerRuntime, ContainerStat};

/// Shared, cloneable handle to everything a request handler needs.
#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub runtime: Arc<dyn ContainerRuntime>,
    pub auth: Arc<AuthService>,
    pub catalog: Arc<ContainerCatalog>,
    pub stats: Arc<StatsHub>,
}

/// The current list of containers, published to every connected interface.
///
/// A `watch` channel is a natural fit: a subscriber sees the current value
/// immediately and then only the updates, which is exactly the behaviour the
/// container stream endpoint needs.
pub struct ContainerCatalog {
    tx: watch::Sender<Arc<Vec<ContainerDto>>>,
}

impl ContainerCatalog {
    pub fn new(initial: Vec<ContainerDto>) -> Self {
        let (tx, _rx) = watch::channel(Arc::new(initial));
        Self { tx }
    }

    pub fn current(&self) -> Arc<Vec<ContainerDto>> {
        self.tx.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<Arc<Vec<ContainerDto>>> {
        self.tx.subscribe()
    }

    /// The display name for a container id, when it is known.
    pub fn name_for(&self, id: &str) -> Option<String> {
        self.tx
            .borrow()
            .iter()
            .find(|container| {
                container.id == id || container.short_id == id || container.name == id
            })
            .map(|container| container.name.clone())
    }

    /// Replace the list, skipping the notification when nothing changed.
    pub fn set(&self, containers: Vec<ContainerDto>) {
        let next = Arc::new(containers);
        if self.tx.borrow().as_ref() == next.as_ref() {
            return;
        }
        self.tx.send_replace(next);
    }
}

/// The most recent stats sample for every running container, broadcast to
/// connected interfaces once per second.
pub struct StatsHub {
    latest: Mutex<HashMap<String, ContainerStat>>,
    dirty: AtomicBool,
    tx: broadcast::Sender<Arc<Vec<ContainerStat>>>,
}

impl StatsHub {
    pub fn new() -> Self {
        let (tx, _rx) = broadcast::channel(16);
        Self {
            latest: Mutex::new(HashMap::new()),
            dirty: AtomicBool::new(false),
            tx,
        }
    }

    pub fn update(&self, stat: ContainerStat) {
        if let Ok(mut latest) = self.latest.lock() {
            latest.insert(stat.id.clone(), stat);
            self.dirty.store(true, Ordering::Relaxed);
        }
    }

    pub fn remove(&self, id: &str) {
        if let Ok(mut latest) = self.latest.lock()
            && latest.remove(id).is_some()
        {
            self.dirty.store(true, Ordering::Relaxed);
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Vec<ContainerStat>>> {
        self.tx.subscribe()
    }

    pub fn snapshot(&self) -> Arc<Vec<ContainerStat>> {
        let mut values: Vec<ContainerStat> = match self.latest.lock() {
            Ok(latest) => latest.values().cloned().collect(),
            Err(poisoned) => poisoned.into_inner().values().cloned().collect(),
        };
        values.sort_by(|a, b| a.id.cmp(&b.id));
        Arc::new(values)
    }

    fn take_dirty(&self) -> bool {
        self.dirty.swap(false, Ordering::Relaxed)
    }

    fn publish(&self) {
        let _ = self.tx.send(self.snapshot());
    }
}

impl Default for StatsHub {
    fn default() -> Self {
        Self::new()
    }
}

/// A one-way shutdown signal shared by every background task.
#[derive(Clone)]
pub struct Shutdown {
    rx: watch::Receiver<bool>,
}

/// The sending half of a [`Shutdown`].
#[derive(Clone)]
pub struct ShutdownHandle {
    tx: watch::Sender<bool>,
}

impl ShutdownHandle {
    pub fn new() -> (Self, Shutdown) {
        let (tx, rx) = watch::channel(false);
        (Self { tx }, Shutdown { rx })
    }

    pub fn trigger(&self) {
        let _ = self.tx.send(true);
    }
}

impl Shutdown {
    pub async fn wait(&mut self) {
        loop {
            if *self.rx.borrow() {
                return;
            }
            if self.rx.changed().await.is_err() {
                return;
            }
        }
    }
}

/// How often the catalog is refreshed even without an event, as a backstop for
/// container state changes that do not produce one.
const CATALOG_REFRESH: Duration = Duration::from_secs(15);
/// How long to wait after the first event before listing, so a burst of events
/// results in a single refresh.
const CATALOG_DEBOUNCE: Duration = Duration::from_millis(200);
/// How often accumulated stats are pushed to subscribers.
const STATS_INTERVAL: Duration = Duration::from_secs(1);
/// How long to wait before subscribing again to a stats stream that ended while
/// the container is still running. A stream ends when the daemon restarts, when
/// a container restarts, or on a transient transport error, and none of those
/// mean the container will never report again.
const STATS_RETRY: Duration = Duration::from_secs(1);

/// Keep the container catalog current from lifecycle events, with a periodic
/// safety-net refresh.
pub async fn run_catalog(
    runtime: Arc<dyn ContainerRuntime>,
    catalog: Arc<ContainerCatalog>,
    mut shutdown: Shutdown,
) {
    let (signal, mut signals) = mpsc::channel::<()>(1);

    // Pump lifecycle events into the coalescing signal.
    let event_runtime = runtime.clone();
    let mut event_shutdown = shutdown.clone();
    let event_signal = signal.clone();
    let event_pump = tokio::spawn(async move {
        loop {
            let mut events = event_runtime.event_stream();
            while let Some(event) = events.next().await {
                if event.is_lifecycle() {
                    let _ = event_signal.try_send(());
                }
            }
            // The stream ended (daemon restarted or connection dropped). Give it
            // a moment before reconnecting so a hard failure cannot spin.
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                _ = event_shutdown.wait() => return,
            }
        }
    });

    refresh_catalog(&runtime, &catalog).await;

    let mut ticker = tokio::time::interval(CATALOG_REFRESH);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticker.tick().await;

    loop {
        tokio::select! {
            _ = shutdown.wait() => break,
            signal = signals.recv() => {
                if signal.is_none() {
                    break;
                }
                tokio::time::sleep(CATALOG_DEBOUNCE).await;
                while signals.try_recv().is_ok() {}
                refresh_catalog(&runtime, &catalog).await;
            }
            _ = ticker.tick() => {
                refresh_catalog(&runtime, &catalog).await;
            }
        }
    }

    event_pump.abort();
}

async fn refresh_catalog(runtime: &Arc<dyn ContainerRuntime>, catalog: &ContainerCatalog) {
    match runtime.list_containers().await {
        Ok(mut containers) => {
            containers.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
            catalog.set(containers);
        }
        Err(error) => {
            tracing::warn!(error = %error, "could not refresh the container list");
        }
    }
}

/// Subscribe to stats for every running container and publish them once a
/// second. Subscriptions follow the catalog, so a container that starts or
/// stops is picked up automatically.
pub async fn run_stats(
    runtime: Arc<dyn ContainerRuntime>,
    stats: Arc<StatsHub>,
    mut catalog: watch::Receiver<Arc<Vec<ContainerDto>>>,
    mut shutdown: Shutdown,
) {
    let mut tasks: HashMap<String, JoinHandle<()>> = HashMap::new();

    // Publisher.
    let publish_stats = stats.clone();
    let mut publish_shutdown = shutdown.clone();
    let publisher = tokio::spawn(async move {
        let mut ticker = tokio::time::interval(STATS_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = publish_shutdown.wait() => break,
                _ = ticker.tick() => {
                    if publish_stats.take_dirty() {
                        publish_stats.publish();
                    }
                }
            }
        }
    });

    reconcile_stats(&runtime, &stats, &mut tasks, catalog.borrow().as_ref());

    loop {
        tokio::select! {
            _ = shutdown.wait() => break,
            changed = catalog.changed() => {
                if changed.is_err() {
                    break;
                }
                let snapshot = catalog.borrow_and_update().clone();
                reconcile_stats(&runtime, &stats, &mut tasks, snapshot.as_ref());
            }
        }
    }

    for (_, handle) in tasks {
        handle.abort();
    }
    publisher.abort();
}

fn reconcile_stats(
    runtime: &Arc<dyn ContainerRuntime>,
    stats: &Arc<StatsHub>,
    tasks: &mut HashMap<String, JoinHandle<()>>,
    containers: &[ContainerDto],
) {
    // A finished task will never produce another sample. Its handle must go, or
    // the container is treated as already subscribed and never gets a channel
    // again. The retry loop below normally keeps a task alive, so this covers a
    // task that ended some other way, such as a panic.
    tasks.retain(|_, handle| !handle.is_finished());

    let running: HashSet<&str> = containers
        .iter()
        .filter(|container| container.state == "running")
        .map(|container| container.id.as_str())
        .collect();

    let stale: Vec<String> = tasks
        .keys()
        .filter(|id| !running.contains(id.as_str()))
        .cloned()
        .collect();
    for id in stale {
        if let Some(handle) = tasks.remove(&id) {
            handle.abort();
        }
        stats.remove(&id);
    }

    for id in running {
        if tasks.contains_key(id) {
            continue;
        }
        let container_id = id.to_string();
        let handle = tokio::spawn(keep_stats_flowing(
            runtime.clone(),
            stats.clone(),
            container_id.clone(),
        ));
        tasks.insert(container_id, handle);
    }
}

/// Keep one container's stats stream flowing. A stream that ends or fails is
/// resubscribed after [`STATS_RETRY`], so a daemon restart or a transient error
/// does not freeze that container's figures for the rest of its life. When the
/// container stops, [`reconcile_stats`] aborts this task.
async fn keep_stats_flowing(
    runtime: Arc<dyn ContainerRuntime>,
    stats: Arc<StatsHub>,
    container_id: String,
) {
    loop {
        let mut stream = runtime.stat_stream(container_id.clone());
        while let Some(item) = stream.next().await {
            match item {
                Ok(stat) => stats.update(stat),
                Err(error) => {
                    tracing::debug!(
                        container = %container_id,
                        error = %error,
                        "stats stream ended; retrying"
                    );
                    break;
                }
            }
        }
        tokio::time::sleep(STATS_RETRY).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::RuntimeError;
    use crate::test_support::FakeRuntime;

    fn container(id: &str, name: &str) -> ContainerDto {
        ContainerDto {
            id: id.to_string(),
            short_id: id.chars().take(12).collect(),
            name: name.to_string(),
            image: "img".to_string(),
            state: "running".to_string(),
            status: "Up".to_string(),
            created: 0,
            labels: std::collections::BTreeMap::new(),
        }
    }

    fn stat(id: &str) -> ContainerStat {
        ContainerStat {
            id: id.to_string(),
            cpu_percent: 0.0,
            mem_usage: 0,
            mem_limit: 0,
            mem_percent: 0.0,
            pids: 0,
        }
    }

    #[test]
    fn a_new_catalog_exposes_its_initial_containers() {
        let catalog = ContainerCatalog::new(vec![container("a", "alpha")]);
        assert_eq!(catalog.current().len(), 1);
        assert_eq!(catalog.current()[0].name, "alpha");
    }

    #[test]
    fn a_catalog_finds_a_container_by_id_short_id_or_name() {
        let catalog = ContainerCatalog::new(vec![container("0123456789abcdef", "alpha")]);
        assert_eq!(
            catalog.name_for("0123456789abcdef").as_deref(),
            Some("alpha")
        );
        assert_eq!(catalog.name_for("0123456789ab").as_deref(), Some("alpha"));
        assert_eq!(catalog.name_for("alpha").as_deref(), Some("alpha"));
        assert!(catalog.name_for("missing").is_none());
    }

    #[test]
    fn setting_an_identical_catalog_does_not_notify_subscribers() {
        let catalog = ContainerCatalog::new(vec![container("a", "alpha")]);
        let mut receiver = catalog.subscribe();
        catalog.set(vec![container("a", "alpha")]);
        assert!(!receiver.has_changed().expect("watch channel open"));
        catalog.set(vec![container("b", "beta")]);
        assert!(receiver.has_changed().expect("watch channel open"));
        assert_eq!(receiver.borrow_and_update()[0].name, "beta");
    }

    #[test]
    fn a_new_stats_hub_has_an_empty_snapshot() {
        assert!(StatsHub::new().snapshot().is_empty());
        assert!(StatsHub::default().snapshot().is_empty());
    }

    #[test]
    fn stats_are_sorted_by_container_id_in_the_snapshot() {
        let hub = StatsHub::new();
        hub.update(stat("c"));
        hub.update(stat("a"));
        hub.update(stat("b"));
        let snapshot = hub.snapshot();
        let ids: Vec<&str> = snapshot.iter().map(|sample| sample.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
    }

    #[test]
    fn updating_a_container_replaces_its_previous_sample() {
        let hub = StatsHub::new();
        let mut first = stat("a");
        first.cpu_percent = 1.0;
        hub.update(first);
        let mut second = stat("a");
        second.cpu_percent = 2.0;
        hub.update(second);
        let snapshot = hub.snapshot();
        assert_eq!(snapshot.len(), 1);
        assert_eq!(snapshot[0].cpu_percent, 2.0);
    }

    #[test]
    fn removing_a_container_drops_its_sample() {
        let hub = StatsHub::new();
        hub.update(stat("a"));
        hub.update(stat("b"));
        hub.remove("a");
        let snapshot = hub.snapshot();
        assert_eq!(snapshot.len(), 1);
        assert_eq!(snapshot[0].id, "b");
    }

    #[test]
    fn only_real_changes_mark_the_hub_dirty() {
        let hub = StatsHub::new();
        assert!(!hub.take_dirty());
        hub.update(stat("a"));
        assert!(hub.take_dirty());
        assert!(!hub.take_dirty());
        hub.remove("never-seen");
        assert!(!hub.take_dirty());
        hub.remove("a");
        assert!(hub.take_dirty());
    }

    #[tokio::test]
    async fn triggering_shutdown_releases_waiters() {
        let (handle, mut shutdown) = ShutdownHandle::new();
        handle.trigger();
        shutdown.wait().await;
    }

    #[tokio::test]
    async fn dropping_the_shutdown_handle_releases_waiters() {
        let (handle, mut shutdown) = ShutdownHandle::new();
        drop(handle);
        shutdown.wait().await;
    }

    #[tokio::test]
    async fn a_cloned_shutdown_observes_the_same_signal() {
        let (handle, shutdown) = ShutdownHandle::new();
        let mut first = shutdown.clone();
        let mut second = shutdown;
        handle.trigger();
        first.wait().await;
        second.wait().await;
    }

    #[tokio::test]
    async fn refreshing_the_catalog_sorts_and_publishes_containers() {
        let runtime: Arc<dyn ContainerRuntime> = Arc::new(FakeRuntime::with_containers(vec![
            container("bbbbbbbbbbbb", "beta"),
            container("aaaaaaaaaaaa", "alpha"),
        ]));
        let catalog = ContainerCatalog::new(Vec::new());
        refresh_catalog(&runtime, &catalog).await;
        let current = catalog.current();
        let names: Vec<&str> = current.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["alpha", "beta"]);
    }

    #[tokio::test]
    async fn a_failed_refresh_keeps_the_previous_catalog() {
        let runtime = FakeRuntime::new();
        runtime.set_list_error(RuntimeError::Backend("daemon down".into()));
        let runtime: Arc<dyn ContainerRuntime> = Arc::new(runtime);
        let catalog = ContainerCatalog::new(vec![container("aaaaaaaaaaaa", "alpha")]);
        refresh_catalog(&runtime, &catalog).await;
        let current = catalog.current();
        let names: Vec<&str> = current.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["alpha"]);
    }

    #[tokio::test]
    async fn a_completed_stats_task_does_not_block_a_new_subscription() {
        let fake = FakeRuntime::new();
        let runtime: Arc<dyn ContainerRuntime> = Arc::new(fake.clone());
        let stats = Arc::new(StatsHub::new());
        let mut tasks = HashMap::new();

        let finished = tokio::spawn(async {});
        while !finished.is_finished() {
            tokio::task::yield_now().await;
        }
        tasks.insert("aaaaaaaaaaaa".to_string(), finished);

        reconcile_stats(
            &runtime,
            &stats,
            &mut tasks,
            &[container("aaaaaaaaaaaa", "alpha")],
        );

        assert!(
            !tasks["aaaaaaaaaaaa"].is_finished(),
            "a finished stats task must be replaced, not treated as a live subscription"
        );
        for (_, handle) in tasks {
            handle.abort();
        }
    }

    #[tokio::test]
    async fn a_stats_stream_that_ends_is_subscribed_again() {
        let fake = FakeRuntime::new();
        let runtime: Arc<dyn ContainerRuntime> = Arc::new(fake.clone());
        let stats = Arc::new(StatsHub::new());
        let mut tasks = HashMap::new();
        let containers = [container("aaaaaaaaaaaa", "alpha")];

        reconcile_stats(&runtime, &stats, &mut tasks, &containers);

        // The scripted stream ends at once, so the first subscription is followed
        // by the retry delay. Without a retry the finished handle stays in the map
        // and the next reconcile skips the container forever.
        tokio::time::sleep(STATS_RETRY + Duration::from_millis(500)).await;
        reconcile_stats(&runtime, &stats, &mut tasks, &containers);

        assert!(
            fake.stat_subscription_count() >= 2,
            "a running container's stats stream was never resubscribed"
        );
        for (_, handle) in tasks {
            handle.abort();
        }
    }
}
