use super::*;

#[test]
fn edits_debounce_and_preserve_new_changes_during_a_failed_write() {
    let mut saver = ConfigSaver::default();
    let now = Instant::now();
    assert!(saver.next_attempt().is_none());
    saver.mark_dirty(now);
    let latest = now + Duration::from_millis(400);
    saver.mark_dirty(latest);
    assert_eq!(saver.next_attempt(), Some(latest + SAVE_DEBOUNCE));
    saver.start(Wake::default(), || Err("busy".into())).unwrap();
    saver.mark_dirty(latest);
    let result = saver.in_flight.take().unwrap().recv().unwrap();
    saver.completed(result);
    assert_eq!(saver.failure(), Some("busy"));
    assert_eq!(saver.next_attempt(), Some(latest + SAVE_DEBOUNCE));
    saver.completed(Err("locked".into()));
    assert_eq!(saver.failure(), Some("locked"));
    saver.completed(Ok(()));
    assert!(saver.failure().is_none());
    saver.completed(Err("again".into()));
    assert_eq!(saver.failure(), Some("again"));
}

#[test]
fn exit_serializes_older_and_latest_snapshots() {
    let mut saver = ConfigSaver::default();
    let (writer, records) = flume::unbounded();
    let first = writer.clone();
    saver.mark_dirty(Instant::now());
    saver
        .start(Wake::default(), move || {
            first.send(1).unwrap();
            Ok(())
        })
        .unwrap();
    saver.mark_dirty(Instant::now());
    assert!(saver.next_attempt().is_none());
    saver
        .finish(move || {
            writer.send(2).unwrap();
            Ok(())
        })
        .unwrap();
    assert_eq!(records.try_iter().collect::<Vec<_>>(), [1, 2]);
}

#[test]
fn exit_skips_clean_state_and_retries_a_failed_write() {
    ConfigSaver::default()
        .finish(|| panic!("unexpected write"))
        .unwrap();
    let mut saver = ConfigSaver::default();
    saver.start(Wake::default(), || Err("busy".into())).unwrap();
    assert_eq!(
        saver.finish(|| Err("still busy".into())),
        Err(ExitSaveError::WriteFailed("still busy".into()))
    );
}

#[test]
fn exit_timeout_never_starts_a_competing_write() {
    let (_writer, rx) = flume::bounded(1);
    let saver = ConfigSaver {
        in_flight: Some(rx),
        changed_at: Some(Instant::now()),
        ..Default::default()
    };
    assert_eq!(
        saver.finish_with_timeout(Duration::ZERO, || panic!("competing write")),
        Err(ExitSaveError::TimedOut)
    );
}

#[test]
fn disconnected_save_worker_reports_failure_and_can_retry() {
    let mut saver = ConfigSaver {
        in_flight: Some(flume::bounded(1).1),
        ..Default::default()
    };
    assert_eq!(saver.poll(), Some(Err(INTERRUPTED.to_owned())));
    assert!(saver.in_flight.is_none());
}

#[test]
fn shutdown_saves_the_last_edit_even_when_the_view_already_observed_it() {
    use crate::core::{config::Change, TestDir};
    let dir = TestDir::new();
    let path = dir.0.join("app.json");
    let (mut store, mut persistence) = crate::core::config::open_at(path.clone());
    let view = store.subscribe();
    let wake = Wake::default();

    store.apply(Change::Timestamp(true));
    assert!(view.take_changed());
    persistence.update(&wake, &store);
    assert!(persistence.failure().is_none());
    let first = persistence.saver.changed_at.unwrap();
    persistence.saver.changed_at = Some(first - SAVE_DEBOUNCE);
    persistence.update(&wake, &store);
    assert!(persistence.failure().is_none());
    assert!(persistence.saver.in_flight.is_some());

    store.apply(Change::AppendCrlf(true));
    assert!(view.take_changed());
    persistence.finish(&store).unwrap();
    let (reloaded, _) = ConfigFile::open_at(path).unwrap();
    assert!(reloaded.serial_preferences.show_timestamp);
    assert!(reloaded.serial_preferences.append_crlf);
    assert_eq!(&reloaded, store.get());
}

#[test]
fn event_only_save_failure_waits_for_a_new_edit_or_exit() {
    let mut saver = ConfigSaver::default();
    let now = Instant::now();
    saver.completed(Err("locked".into()));
    assert_eq!(saver.failure(), Some("locked"));
    assert!(saver.next_attempt().is_none());
    saver.mark_dirty(now);
    assert_eq!(saver.next_attempt(), Some(now + SAVE_DEBOUNCE));
}

#[test]
fn exit_saves_a_failure_already_reported_to_the_view() {
    let mut saver = ConfigSaver::default();
    saver.completed(Err("busy".into()));
    assert_eq!(
        saver.finish(|| Err("exit".into())),
        Err(ExitSaveError::WriteFailed("exit".into()))
    );
}
