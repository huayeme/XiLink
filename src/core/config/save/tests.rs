use super::*;

#[test]
fn edits_debounce_and_failures_back_off_until_a_success() {
    let mut saver = ConfigSaver::default();
    let now = Instant::now();
    assert!(saver.next_attempt().is_none());
    saver.mark_dirty(now);
    let latest = now + Duration::from_millis(400);
    saver.mark_dirty(latest);
    assert_eq!(
        saver.next_attempt(),
        Some(latest + Duration::from_millis(500))
    );
    let failed = latest + SAVE_DEBOUNCE;
    assert_eq!(
        saver.completed(failed, Err("busy".into())).as_deref(),
        Some("busy")
    );
    saver.mark_dirty(failed);
    assert_eq!(saver.next_attempt(), Some(failed + Duration::from_secs(5)));
    assert!(saver
        .completed(failed + SAVE_RETRY_DELAY, Err("locked".into()))
        .is_none());
    assert_eq!(saver.failure(), Some("locked"));
    saver.completed(failed + SAVE_RETRY_DELAY * 2, Ok(()));
    assert!(saver.failure().is_none());
    assert_eq!(
        saver
            .completed(failed + SAVE_RETRY_DELAY * 3, Err("again".into()))
            .as_deref(),
        Some("again")
    );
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
    assert!(persistence.update(&wake, &store).is_none());
    let first = persistence.saver.changed_at.unwrap();
    persistence.saver.changed_at = Some(first - SAVE_DEBOUNCE);
    assert!(persistence.update(&wake, &store).is_none());
    assert!(persistence.saver.in_flight.is_some());

    store.apply(Change::AppendCrlf(true));
    assert!(view.take_changed());
    persistence.finish(&store).unwrap();
    let (reloaded, _) = ConfigFile::open_at(path).unwrap();
    assert!(reloaded.serial_preferences.show_timestamp);
    assert!(reloaded.serial_preferences.append_crlf);
    assert_eq!(&reloaded, store.get());
}
