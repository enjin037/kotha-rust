//! Transactional in-memory settings coordinator.
//!
//! Hydrates `AppSettings` once on startup from `settings.json`, serves zero-I/O snapshots on
//! hot paths (`dictation`, `meetings`, tray tooltips, idle watchdog), and serializes every
//! UI or tray mutation through one apply -> persist -> reverse-rollback -> evict -> notify pipeline.

use crate::settings::{self, AppSettings};
use crate::worker_runtime::WorkerStatusInfo;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

/// One-shot revert action returned by `ShortcutsAdapter::apply`, preserving swap-safe
/// `Option<Shortcut>` rollback semantics without leaking Tauri shortcut types here.
pub type ShortcutRollbackFn = Box<dyn FnOnce() + Send>;

pub trait ShortcutsAdapter: Send + Sync {
    fn apply(
        &self,
        dictation_hotkey: &str,
        phonetic_hotkey: &str,
    ) -> Result<ShortcutRollbackFn, String>;
}

pub trait PhoneticHookAdapter: Send + Sync {
    fn current_config(&self) -> (bool, bool);
    fn sync_config(&self, pause_in_code: bool, bangla_digits: bool);
    fn is_enabled(&self) -> bool;
    fn set_enabled(&self, enabled: bool) -> Result<bool, String>;
}

pub trait AutostartAdapter: Send + Sync {
    fn set_launch_on_login(&self, enabled: bool) -> Result<(), String>;
}

pub trait BackendEvictor: Send + Sync {
    fn evict_for_backend_switch(&self) -> WorkerStatusInfo;
}

impl BackendEvictor for crate::worker_runtime::LocalWorkerRuntime {
    fn evict_for_backend_switch(&self) -> WorkerStatusInfo {
        crate::worker_runtime::LocalWorkerRuntime::evict_for_backend_switch(self)
    }
}

pub trait SettingsObserver: Send + Sync {
    fn on_settings_changed(&self, saved: &AppSettings);
    fn on_worker_status_changed(&self, status: WorkerStatusInfo);
}

pub struct CoordinatorAdapters {
    pub shortcuts: Arc<dyn ShortcutsAdapter>,
    pub phonetic: Arc<dyn PhoneticHookAdapter>,
    pub autostart: Arc<dyn AutostartAdapter>,
    pub backend_evictor: Arc<dyn BackendEvictor>,
    pub observer: Arc<dyn SettingsObserver>,
}

struct CoordinatorInner {
    config_dir: PathBuf,
    current: RwLock<AppSettings>,
    /// Tracks whether startup hydrated defaults from a corrupt `settings.json`, ensuring the
    /// next save still clears any stale Windows Run entry even when `launch_on_login == false`.
    hydrated_from_corrupt_file: AtomicBool,
    /// Serializes transactional apply -> persist -> rollback -> cache update so concurrent
    /// UI saves and tray/hotkey toggles never lose updates or interleave rollback steps.
    tx_lock: Mutex<()>,
    adapters: CoordinatorAdapters,
}

/// Authoritative in-memory owner of `AppSettings` and its transactional OS side effects.
#[derive(Clone)]
pub struct SettingsCoordinator {
    inner: Arc<CoordinatorInner>,
}

impl SettingsCoordinator {
    /// Load `settings.json` once into memory, logging a warning and falling back to defaults
    /// if the file is corrupt so startup never bricks the tray application.
    pub fn hydrate(config_dir: PathBuf, adapters: CoordinatorAdapters) -> Self {
        let (initial, corrupt) = match settings::load_settings(&config_dir) {
            Ok(s) => (s, false),
            Err(err) => {
                eprintln!(
                    "[Kotha Settings] Warning: failed to load settings on startup ({err}); using defaults."
                );
                (AppSettings::default(), true)
            }
        };
        let coord = Self::with_initial(config_dir, initial, adapters);
        coord
            .inner
            .hydrated_from_corrupt_file
            .store(corrupt, Ordering::Release);
        coord
    }

    pub fn with_initial(
        config_dir: PathBuf,
        initial: AppSettings,
        adapters: CoordinatorAdapters,
    ) -> Self {
        Self {
            inner: Arc::new(CoordinatorInner {
                config_dir,
                current: RwLock::new(initial.sanitized()),
                hydrated_from_corrupt_file: AtomicBool::new(false),
                tx_lock: Mutex::new(()),
                adapters,
            }),
        }
    }

    /// Return a cloned snapshot from the authoritative in-memory cache with zero disk I/O.
    pub fn current(&self) -> AppSettings {
        self.inner
            .current
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Execute a transactional UI settings save: apply raw shortcuts first (preserving
    /// collision rejection before `sanitized()`), apply phonetic & autostart side effects,
    /// persist to `settings.json`, reverse-rollback on any failure, update cache only on
    /// success, evict the Local LLM Worker if GPU backend changed, and notify observers.
    pub fn apply_and_save(&self, next: AppSettings) -> Result<AppSettings, String> {
        let (saved, evicted_status) = {
            let _tx_guard = self
                .inner
                .tx_lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            self.apply_and_save_locked(next, true)?
        };
        self.notify_observers(&saved, evicted_status);
        Ok(saved)
    }

    /// Apply a mutation closure to the current cached settings under the same serialized
    /// transaction pipeline (used by tray menu items and global phonetic toggle hotkey).
    /// Skips shortcut re-registration when neither hotkey changed so a startup fallback
    /// hotkey never locks out tray toggles or the phonetic toggle hotkey.
    pub fn update(&self, mutate: impl FnOnce(&mut AppSettings)) -> Result<AppSettings, String> {
        let (saved, evicted_status) = {
            let _tx_guard = self
                .inner
                .tx_lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut draft = self.current();
            mutate(&mut draft);
            self.apply_and_save_locked(draft, false)?
        };
        self.notify_observers(&saved, evicted_status);
        Ok(saved)
    }

    fn notify_observers(&self, saved: &AppSettings, evicted_status: Option<WorkerStatusInfo>) {
        // Invoked after releasing `tx_lock` so synchronous listeners calling `update()` cannot deadlock.
        if let Some(status) = evicted_status {
            self.inner.adapters.observer.on_worker_status_changed(status);
        }
        self.inner.adapters.observer.on_settings_changed(saved);
    }

    fn apply_and_save_locked(
        &self,
        next: AppSettings,
        force_shortcut_apply: bool,
    ) -> Result<(AppSettings, Option<WorkerStatusInfo>), String> {
        let prev = self.current();
        let adapters = &self.inner.adapters;

        // 1. Validate & apply raw shortcuts BEFORE sanitizing on UI saves so colliding hotkeys
        //    return an explicit error instead of being silently rewritten by `sanitized()`.
        let shortcuts_changed =
            prev.hotkey != next.hotkey || prev.phonetic_hotkey != next.phonetic_hotkey;
        let shortcut_rollback: Option<ShortcutRollbackFn> =
            if force_shortcut_apply || shortcuts_changed {
                Some(
                    adapters
                        .shortcuts
                        .apply(&next.hotkey, &next.phonetic_hotkey)?,
                )
            } else {
                None
            };

        let mut undo_stack: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
        if let Some(rb) = shortcut_rollback {
            undo_stack.push(rb);
        }

        let clean = next.sanitized();

        // 2. Sync phonetic config and enable/disable hook if changed.
        let (prev_pause_in_code, prev_bangla_digits) = adapters.phonetic.current_config();
        let prev_phonetic_enabled = adapters.phonetic.is_enabled();
        let phonetic_changed = prev_phonetic_enabled != clean.phonetic_keyboard_enabled;

        adapters
            .phonetic
            .sync_config(clean.phonetic_pause_in_code, clean.phonetic_bangla_digits);
        let phonetic_for_cfg = Arc::clone(&adapters.phonetic);
        undo_stack.push(Box::new(move || {
            phonetic_for_cfg.sync_config(prev_pause_in_code, prev_bangla_digits);
        }));

        if phonetic_changed {
            if let Err(err) = adapters
                .phonetic
                .set_enabled(clean.phonetic_keyboard_enabled)
            {
                run_rollbacks(undo_stack);
                return Err(err);
            }
            let phonetic_for_enable = Arc::clone(&adapters.phonetic);
            undo_stack.push(Box::new(move || {
                if let Err(rb_err) = phonetic_for_enable.set_enabled(prev_phonetic_enabled) {
                    eprintln!("[Kotha Settings] Warning: phonetic hook rollback failed: {rb_err}");
                }
            }));
        }

        // 3. Apply Windows login autostart if changed (or once after corrupt startup JSON).
        let was_corrupt = self
            .inner
            .hydrated_from_corrupt_file
            .load(Ordering::Acquire);
        let launch_changed = was_corrupt || prev.launch_on_login != clean.launch_on_login;
        if launch_changed {
            if let Err(err) = adapters.autostart.set_launch_on_login(clean.launch_on_login) {
                run_rollbacks(undo_stack);
                return Err(err);
            }
            let autostart_for_rb = Arc::clone(&adapters.autostart);
            let prev_launch = prev.launch_on_login;
            undo_stack.push(Box::new(move || {
                if let Err(rb_err) = autostart_for_rb.set_launch_on_login(prev_launch) {
                    eprintln!("[Kotha Settings] Warning: autostart rollback failed: {rb_err}");
                }
            }));
        }

        // 4. Persist to `settings.json`; on error, reverse-rollback every applied OS side effect.
        let saved = match settings::save_settings(&self.inner.config_dir, clean) {
            Ok(s) => s,
            Err(err) => {
                run_rollbacks(undo_stack);
                return Err(err);
            }
        };

        self.inner
            .hydrated_from_corrupt_file
            .store(false, Ordering::Release);

        // 5. Commit new authoritative cache snapshot BEFORE notifying observers so listeners
        //    calling `current()` never observe stale settings.
        {
            let mut guard = self
                .inner
                .current
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard = saved.clone();
        }

        // 6. Evict GPU-backend-sensitive Local LLM Worker only after persist succeeds.
        let evicted_status = (prev.gpu_backend != saved.gpu_backend)
            .then(|| adapters.backend_evictor.evict_for_backend_switch());

        Ok((saved, evicted_status))
    }
}

fn run_rollbacks(stack: Vec<Box<dyn FnOnce() + Send>>) {
    for step in stack.into_iter().rev() {
        step();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{GpuBackend, OutputStyle, TranscriptionMode};
    use std::fs;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("kotha_settings_coord_{name}_{nanos}"))
    }

    #[derive(Default)]
    struct TestHarness {
        log: Arc<Mutex<Vec<String>>>,
        fail_phonetic: Arc<AtomicBool>,
        fail_autostart: Arc<AtomicBool>,
        phonetic_config: Arc<Mutex<(bool, bool)>>,
        phonetic_enabled: Arc<AtomicBool>,
        evictions: Arc<AtomicUsize>,
        worker_events: Arc<Mutex<Vec<WorkerStatusInfo>>>,
        settings_events: Arc<Mutex<Vec<AppSettings>>>,
    }

    impl TestHarness {
        fn new() -> Self {
            Self {
                phonetic_config: Arc::new(Mutex::new((true, true))),
                ..Self::default()
            }
        }

        fn coordinator(&self, config_dir: PathBuf) -> SettingsCoordinator {
            let adapters = CoordinatorAdapters {
                shortcuts: Arc::new(FakeShortcuts {
                    log: Arc::clone(&self.log),
                }),
                phonetic: Arc::new(FakePhonetic {
                    log: Arc::clone(&self.log),
                    fail: Arc::clone(&self.fail_phonetic),
                    config: Arc::clone(&self.phonetic_config),
                    enabled: Arc::clone(&self.phonetic_enabled),
                }),
                autostart: Arc::new(FakeAutostart {
                    log: Arc::clone(&self.log),
                    fail: Arc::clone(&self.fail_autostart),
                }),
                backend_evictor: Arc::new(FakeEvictor {
                    log: Arc::clone(&self.log),
                    evictions: Arc::clone(&self.evictions),
                }),
                observer: Arc::new(FakeObserver {
                    log: Arc::clone(&self.log),
                    worker_events: Arc::clone(&self.worker_events),
                    settings_events: Arc::clone(&self.settings_events),
                }),
            };
            SettingsCoordinator::hydrate(config_dir, adapters)
        }

        fn actions(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }
    }

    struct FakeShortcuts {
        log: Arc<Mutex<Vec<String>>>,
    }

    impl ShortcutsAdapter for FakeShortcuts {
        fn apply(
            &self,
            dictation_hotkey: &str,
            phonetic_hotkey: &str,
        ) -> Result<ShortcutRollbackFn, String> {
            self.log
                .lock()
                .unwrap()
                .push(format!("shortcuts.apply({dictation_hotkey},{phonetic_hotkey})"));
            if dictation_hotkey.trim().eq_ignore_ascii_case(phonetic_hotkey.trim()) {
                return Err(
                    "dictation shortcut and phonetic keyboard shortcut cannot be the same."
                        .to_string(),
                );
            }
            let log = Arc::clone(&self.log);
            Ok(Box::new(move || {
                log.lock().unwrap().push("shortcuts.rollback".to_string());
            }))
        }
    }

    struct FakePhonetic {
        log: Arc<Mutex<Vec<String>>>,
        fail: Arc<AtomicBool>,
        config: Arc<Mutex<(bool, bool)>>,
        enabled: Arc<AtomicBool>,
    }

    impl PhoneticHookAdapter for FakePhonetic {
        fn current_config(&self) -> (bool, bool) {
            *self.config.lock().unwrap()
        }

        fn sync_config(&self, pause_in_code: bool, bangla_digits: bool) {
            *self.config.lock().unwrap() = (pause_in_code, bangla_digits);
            self.log
                .lock()
                .unwrap()
                .push(format!("phonetic.sync({pause_in_code},{bangla_digits})"));
        }

        fn is_enabled(&self) -> bool {
            self.enabled.load(Ordering::SeqCst)
        }

        fn set_enabled(&self, enabled: bool) -> Result<bool, String> {
            self.log
                .lock()
                .unwrap()
                .push(format!("phonetic.set_enabled({enabled})"));
            if self.fail.load(Ordering::SeqCst) && enabled {
                return Err("hook install denied".to_string());
            }
            self.enabled.store(enabled, Ordering::SeqCst);
            Ok(enabled)
        }
    }

    struct FakeAutostart {
        log: Arc<Mutex<Vec<String>>>,
        fail: Arc<AtomicBool>,
    }

    impl AutostartAdapter for FakeAutostart {
        fn set_launch_on_login(&self, enabled: bool) -> Result<(), String> {
            self.log
                .lock()
                .unwrap()
                .push(format!("autostart.set({enabled})"));
            if self.fail.load(Ordering::SeqCst) && enabled {
                return Err("registry write failed".to_string());
            }
            Ok(())
        }
    }

    struct FakeEvictor {
        log: Arc<Mutex<Vec<String>>>,
        evictions: Arc<AtomicUsize>,
    }

    impl BackendEvictor for FakeEvictor {
        fn evict_for_backend_switch(&self) -> WorkerStatusInfo {
            self.evictions.fetch_add(1, Ordering::SeqCst);
            self.log.lock().unwrap().push("backend.evict".to_string());
            WorkerStatusInfo {
                running: false,
                device: None,
                model_path: None,
            }
        }
    }

    struct FakeObserver {
        log: Arc<Mutex<Vec<String>>>,
        worker_events: Arc<Mutex<Vec<WorkerStatusInfo>>>,
        settings_events: Arc<Mutex<Vec<AppSettings>>>,
    }

    impl SettingsObserver for FakeObserver {
        fn on_settings_changed(&self, saved: &AppSettings) {
            self.log
                .lock()
                .unwrap()
                .push("observer.settings_changed".to_string());
            self.settings_events.lock().unwrap().push(saved.clone());
        }

        fn on_worker_status_changed(&self, status: WorkerStatusInfo) {
            self.log
                .lock()
                .unwrap()
                .push("observer.worker_status_changed".to_string());
            self.worker_events.lock().unwrap().push(status);
        }
    }

    #[test]
    fn hydrates_defaults_when_missing_and_serves_cache_without_disk_reads() {
        let dir = unique_temp_dir("cache");
        let harness = TestHarness::new();
        let coord = harness.coordinator(dir.clone());
        assert_eq!(coord.current(), AppSettings::default());

        let saved = coord
            .apply_and_save(AppSettings {
                mode: TranscriptionMode::Local,
                output_style: OutputStyle::CleanBangla,
                ..AppSettings::default()
            })
            .expect("save should succeed");
        assert_eq!(saved.mode, TranscriptionMode::Local);

        // Delete persisted settings.json externally and confirm hot-path reads stay in-memory.
        fs::remove_dir_all(&dir).expect("cleanup temp dir");
        assert_eq!(coord.current().mode, TranscriptionMode::Local);
        assert_eq!(coord.current().output_style, OutputStyle::CleanBangla);
    }

    #[test]
    fn applies_side_effects_in_order_persists_and_notifies_observer() {
        let dir = unique_temp_dir("order");
        let harness = TestHarness::new();
        let coord = harness.coordinator(dir.clone());

        let next = AppSettings {
            hotkey: "Ctrl+Shift+Space".to_string(),
            phonetic_hotkey: "Ctrl+Shift+B".to_string(),
            phonetic_keyboard_enabled: true,
            phonetic_pause_in_code: false,
            phonetic_bangla_digits: false,
            launch_on_login: true,
            ..AppSettings::default()
        };
        let saved = coord.apply_and_save(next).expect("save should succeed");
        assert!(saved.phonetic_keyboard_enabled);
        assert!(saved.launch_on_login);

        assert_eq!(
            harness.actions(),
            vec![
                "shortcuts.apply(Ctrl+Shift+Space,Ctrl+Shift+B)",
                "phonetic.sync(false,false)",
                "phonetic.set_enabled(true)",
                "autostart.set(true)",
                "observer.settings_changed",
            ]
        );
        let raw = fs::read_to_string(settings::settings_path(&dir)).expect("settings.json exists");
        assert!(!raw.contains("apiKey"));
        assert!(!raw.contains("api_key"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_colliding_raw_hotkeys_before_sanitizing_with_zero_side_effects() {
        let dir = unique_temp_dir("collide");
        let harness = TestHarness::new();
        let coord = harness.coordinator(dir.clone());

        let err = coord
            .apply_and_save(AppSettings {
                hotkey: "Ctrl+Alt+Space".to_string(),
                phonetic_hotkey: "ctrl+alt+space".to_string(),
                phonetic_keyboard_enabled: true,
                launch_on_login: true,
                ..AppSettings::default()
            })
            .expect_err("colliding raw hotkeys must fail before sanitized()");
        assert!(err.contains("cannot be the same"));
        assert_eq!(
            harness.actions(),
            vec!["shortcuts.apply(Ctrl+Alt+Space,ctrl+alt+space)"]
        );
        assert_eq!(coord.current(), AppSettings::default());
        assert!(!settings::settings_path(&dir).exists());
    }

    #[test]
    fn rolls_back_shortcuts_and_phonetic_config_when_phonetic_hook_enable_fails() {
        let dir = unique_temp_dir("phonetic_fail");
        let harness = TestHarness::new();
        harness.fail_phonetic.store(true, Ordering::SeqCst);
        let coord = harness.coordinator(dir.clone());

        let err = coord
            .apply_and_save(AppSettings {
                phonetic_keyboard_enabled: true,
                phonetic_pause_in_code: false,
                phonetic_bangla_digits: false,
                launch_on_login: true,
                ..AppSettings::default()
            })
            .expect_err("phonetic hook failure should propagate");
        assert_eq!(err, "hook install denied");
        assert_eq!(
            harness.actions(),
            vec![
                "shortcuts.apply(Ctrl+Alt+Space,Ctrl+Alt+B)",
                "phonetic.sync(false,false)",
                "phonetic.set_enabled(true)",
                "phonetic.sync(true,true)",
                "shortcuts.rollback",
            ]
        );
        assert_eq!(*harness.phonetic_config.lock().unwrap(), (true, true));
        assert_eq!(coord.current(), AppSettings::default());
        assert!(!settings::settings_path(&dir).exists());
    }

    #[test]
    fn rolls_back_autostart_failure_in_exact_reverse_order() {
        let dir = unique_temp_dir("autostart_fail");
        let harness = TestHarness::new();
        harness.fail_autostart.store(true, Ordering::SeqCst);
        let coord = harness.coordinator(dir.clone());

        let err = coord
            .apply_and_save(AppSettings {
                phonetic_keyboard_enabled: true,
                phonetic_pause_in_code: false,
                phonetic_bangla_digits: true,
                launch_on_login: true,
                ..AppSettings::default()
            })
            .expect_err("autostart failure should propagate");
        assert_eq!(err, "registry write failed");
        assert_eq!(
            harness.actions(),
            vec![
                "shortcuts.apply(Ctrl+Alt+Space,Ctrl+Alt+B)",
                "phonetic.sync(false,true)",
                "phonetic.set_enabled(true)",
                "autostart.set(true)",
                "phonetic.set_enabled(false)",
                "phonetic.sync(true,true)",
                "shortcuts.rollback",
            ]
        );
        assert!(!harness.phonetic_enabled.load(Ordering::SeqCst));
        assert_eq!(coord.current(), AppSettings::default());
        assert!(!settings::settings_path(&dir).exists());
    }

    #[test]
    fn rolls_back_all_os_side_effects_when_disk_persist_fails() {
        let blocker_file = unique_temp_dir("persist_blocker");
        fs::write(&blocker_file, b"not a directory").expect("create blocker file");

        let harness = TestHarness::new();
        let coord = harness.coordinator(blocker_file.clone());

        let err = coord
            .apply_and_save(AppSettings {
                phonetic_keyboard_enabled: true,
                phonetic_pause_in_code: false,
                phonetic_bangla_digits: false,
                launch_on_login: true,
                gpu_backend: GpuBackend::Cuda,
                ..AppSettings::default()
            })
            .expect_err("writing under a regular file must fail");
        assert!(!err.is_empty());

        assert_eq!(
            harness.actions(),
            vec![
                "shortcuts.apply(Ctrl+Alt+Space,Ctrl+Alt+B)",
                "phonetic.sync(false,false)",
                "phonetic.set_enabled(true)",
                "autostart.set(true)",
                "autostart.set(false)",
                "phonetic.set_enabled(false)",
                "phonetic.sync(true,true)",
                "shortcuts.rollback",
            ]
        );
        assert_eq!(harness.evictions.load(Ordering::SeqCst), 0);
        assert!(harness.settings_events.lock().unwrap().is_empty());
        assert_eq!(coord.current(), AppSettings::default());

        let _ = fs::remove_file(&blocker_file);
    }

    #[test]
    fn evicts_worker_runtime_and_emits_status_only_when_gpu_backend_changes() {
        let dir = unique_temp_dir("backend_evict");
        let harness = TestHarness::new();
        let coord = harness.coordinator(dir.clone());

        // Same backend (Vulkan -> Vulkan): zero eviction.
        coord
            .apply_and_save(AppSettings {
                auto_paste: false,
                ..AppSettings::default()
            })
            .expect("first save");
        assert_eq!(harness.evictions.load(Ordering::SeqCst), 0);
        assert!(harness.worker_events.lock().unwrap().is_empty());

        // Backend changed (Vulkan -> Cuda): single eviction + worker status event.
        coord
            .apply_and_save(AppSettings {
                auto_paste: false,
                gpu_backend: GpuBackend::Cuda,
                ..AppSettings::default()
            })
            .expect("second save");
        assert_eq!(harness.evictions.load(Ordering::SeqCst), 1);
        assert_eq!(harness.worker_events.lock().unwrap().len(), 1);
        assert_eq!(coord.current().gpu_backend, GpuBackend::Cuda);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tray_update_uses_same_transaction_and_rolls_back_on_persist_failure() {
        let blocker_file = unique_temp_dir("tray_blocker");
        fs::write(&blocker_file, b"not a directory").expect("create blocker file");

        let harness = TestHarness::new();
        let coord = harness.coordinator(blocker_file.clone());

        let err = coord
            .update(|s| s.phonetic_keyboard_enabled = true)
            .expect_err("tray update must fail when persist fails");
        assert!(!err.is_empty());
        assert!(!harness.phonetic_enabled.load(Ordering::SeqCst));
        assert!(!coord.current().phonetic_keyboard_enabled);
        // Unchanged hotkeys must be skipped on tray updates so startup fallback hotkeys never lock out tray toggles.
        assert!(!harness
            .actions()
            .iter()
            .any(|a| a.starts_with("shortcuts.apply")));

        let _ = fs::remove_file(&blocker_file);
    }

    #[test]
    fn corrupt_settings_json_hydrates_defaults_and_clears_autostart_on_first_save() {
        let dir = unique_temp_dir("corrupt");
        fs::create_dir_all(&dir).unwrap();
        fs::write(settings::settings_path(&dir), "{ not valid json").unwrap();

        let harness = TestHarness::new();
        let coord = harness.coordinator(dir.clone());
        assert_eq!(coord.current(), AppSettings::default());

        coord
            .apply_and_save(AppSettings::default())
            .expect("first save after corrupt file should succeed");
        assert!(harness
            .actions()
            .contains(&"autostart.set(false)".to_string()));

        let _ = fs::remove_dir_all(&dir);
    }
}
