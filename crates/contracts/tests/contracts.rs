use burstpeer_contracts::*;

#[test]
fn full_v2_identity_cannot_collapse_to_twenty_bytes() {
    let first = Hash32([0x11; 32]);
    let mut second = first;
    second.0[31] = 0x22;
    assert!(!TorrentHashes::V2(first).shares_alias(TorrentHashes::V2(second)));
    let v1 = Hash20([3; 20]);
    let hybrid = TorrentHashes::Hybrid { v1, v2: first };
    assert!(hybrid.shares_alias(TorrentHashes::V1(v1)));
    assert!(hybrid.shares_alias(TorrentHashes::V2(first)));
}

#[test]
fn hash_decoder_rejects_non_ascii_and_wrong_lengths() {
    let original = Hash32([0xab; 32]);
    assert_eq!(Hash32::from_hex(&original.to_string()).unwrap(), original);
    assert!(Hash32::from_hex(&"0".repeat(40)).is_err());
    assert!(Hash20::from_hex(&"é".repeat(20)).is_err());
    assert!(Hash20::from_hex(&"gg".repeat(20)).is_err());
}

#[test]
fn event_gap_and_reconnect_need_a_new_snapshot() {
    let snapshot = SessionSnapshot {
        id: SessionId(1),
        generation: 4,
        sequence: 17,
        ..Default::default()
    };
    let mut cursor = EventCursor::after_snapshot(&snapshot).unwrap();
    let mut event = EventEnvelope {
        schema_version: SCHEMA_VERSION,
        session_id: snapshot.id,
        generation: 4,
        sequence: 19,
        revision: Revision(0),
        request_id: None,
        operation_id: None,
        created_at: UtcMillis(0),
        event: Event::SnapshotInvalidated,
    };
    assert_eq!(
        cursor.accept(&event).unwrap_err().code,
        ErrorCode::RevisionConflict
    );
    assert_eq!(cursor.next_sequence, 18);
    event.sequence = 18;
    event.generation = 5;
    assert!(cursor.accept(&event).is_err());
    event.generation = 4;
    cursor.accept(&event).unwrap();
    assert_eq!(cursor.next_sequence, 19);
}

#[test]
fn zero_rate_is_explicitly_blocked_and_never_unlimited() {
    assert!(RateLimit::limited(0, 100).is_err());
    assert!(RateLimit::limited(100, 0).is_err());
    assert_eq!(RateLimit::Blocked.ceiling_bytes_per_second(), Some(0));
    assert_eq!(RateLimit::Unlimited.ceiling_bytes_per_second(), None);
    assert_eq!(
        RateLimit::limited(1000, 2000)
            .unwrap()
            .ceiling_bytes_per_second(),
        Some(1000)
    );
}

#[test]
fn received_subset_and_full_seed_are_different() {
    let mut torrent = TorrentSnapshot {
        metadata_revision: Some(Revision(1)),
        total_bytes: 1000,
        selected_bytes: 100,
        verified_bytes: 100,
        selected_verified_bytes: 100,
        ..Default::default()
    };
    torrent.validate().unwrap();
    assert!(torrent.selected_complete());
    assert!(!torrent.full_seed());
    torrent.selected_verified_bytes = 101;
    assert_eq!(torrent.validate().unwrap_err().code, ErrorCode::Integrity);
    assert!(!TorrentSnapshot::default().full_seed());
}

#[test]
fn unavailable_data_is_distinct_from_zero() {
    assert_ne!(
        Presence::Present(0_u64),
        Presence::Absent(AbsenceReason::BackendBlocked)
    );
    assert_ne!(Presence::<u64>::default(), Presence::Present(0));
}

#[test]
fn accepted_is_not_terminal() {
    assert!(!OperationState::Accepted.is_terminal());
    assert!(!OperationState::Running.is_terminal());
    assert!(OperationState::Succeeded.is_terminal());
    assert!(OperationState::Cancelled.is_terminal());
    assert!(OperationState::Failed(AppError::new(ErrorCode::Io, "Unavailable")).is_terminal());
}

#[test]
fn source_debug_never_leaks_tracker_credentials_or_paths() {
    for source in [
        TorrentSource::Magnet("magnet:?xt=urn:btih:abc&tr=https://tracker/passkey-secret".into()),
        TorrentSource::Url("https://user:password@tracker/private".into()),
        TorrentSource::File("C:/private/secret.torrent".into()),
        TorrentSource::Bytes(b"private metadata".to_vec()),
    ] {
        let output = format!("{source:?}");
        assert!(output.contains("redacted"));
        assert!(!output.contains("private"));
        assert!(!output.contains("password"));
        assert!(!output.contains("passkey"));
    }
}

#[test]
fn coordinates_must_be_finite_and_valid() {
    assert!(GeoCoordinates::new(f64::NAN, 1.0).is_err());
    assert!(GeoCoordinates::new(1.0, f64::INFINITY).is_err());
    assert!(GeoCoordinates::new(91.0, 0.0).is_err());
    assert!(GeoCoordinates::new(45.0, 12.0).is_ok());
}

#[test]
fn revision_overflow_is_a_typed_error() {
    assert_eq!(
        Revision(u64::MAX).next().unwrap_err().code,
        ErrorCode::ResourceLimit
    );
}
