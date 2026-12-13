use burstpeer_contracts::*;
use burstpeer_geolocation::*;
use std::{
    collections::HashMap,
    io::Cursor,
    net::IpAddr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

const HEADER: &str = "cidr,country_code,region,city,latitude,longitude,level,accuracy_radius_km\n";

#[test]
fn dbip_country_range_boundaries_ipv6_and_absence_are_explicit() {
    let data =
        "\"8.8.8.0\",\"8.8.8.255\",\"US\"\n9.9.9.0,9.9.9.255,DE\n2001:4860::,2001:4860::ffff,US\n";
    let db = DbIpCountryProvider::from_reader(Cursor::new(data), "synthetic-country-fixture", 10)
        .unwrap();
    for (ip, country) in [
        ("8.8.8.0", "US"),
        ("8.8.8.255", "US"),
        ("9.9.9.9", "DE"),
        ("2001:4860::12", "US"),
        ("::ffff:8.8.8.8", "US"),
    ] {
        let Presence::Present(location) = db.lookup(ip.parse().unwrap()).unwrap() else {
            panic!("expected fixture range")
        };
        assert_eq!(location.country_code, Presence::Present(country.into()));
        assert_eq!(location.level, Presence::Present(GeoLevel::Country));
        assert_eq!(
            location.coordinates,
            Presence::Absent(AbsenceReason::NotAvailable)
        );
    }
    assert_eq!(
        db.lookup("8.8.9.0".parse().unwrap()).unwrap(),
        Presence::Absent(AbsenceReason::NotAvailable)
    );
    assert_eq!(
        db.lookup("127.0.0.1".parse().unwrap()).unwrap(),
        Presence::Absent(AbsenceReason::PrivateAddress)
    );
}

#[test]
fn dbip_rejects_ambiguous_ranges_families_codes_and_resource_excess() {
    for bad in [
        "8.8.8.0,8.8.8.255,US\n8.8.8.128,8.8.9.255,DE\n",
        "8.8.9.0,8.8.8.0,US\n",
        "8.8.8.0,2001:4860::,US\n",
        "8.8.8.0,8.8.8.255,United States\n",
    ] {
        assert!(DbIpCountryProvider::from_reader(Cursor::new(bad), "fixture", 10).is_err());
    }
    assert!(
        DbIpCountryProvider::from_reader(Cursor::new("8.8.8.0,8.8.8.255,US\n"), "fixture", 0)
            .is_err()
    );
    assert!(DbIpCountryProvider::from_reader(Cursor::new(""), "fixture", 10).is_err());
    assert!(
        DbIpCountryProvider::from_reader(Cursor::new("a".repeat(20_000)), "fixture", 10).is_err()
    );
}

fn provider(rows: &str) -> CsvGeoProvider {
    CsvGeoProvider::from_reader(
        Cursor::new(format!("{HEADER}{rows}")),
        "test-only-not-real-geodata",
        100,
    )
    .unwrap()
}

#[test]
fn longest_prefix_keeps_approximation_level_and_missing_radius() {
    let provider =
        provider("8.0.0.0/8,US,,,,,country,\n8.8.8.0/24,US,Test region,Test city,45,12,city,\n");
    let Presence::Present(city) = provider.lookup("8.8.8.8".parse().unwrap()).unwrap() else {
        panic!("expected a fixture result")
    };
    assert_eq!(city.level, Presence::Present(GeoLevel::City));
    assert_eq!(
        city.coordinates,
        Presence::Present(GeoCoordinates::new(45.0, 12.0).unwrap())
    );
    assert_eq!(
        city.accuracy_radius_km,
        Presence::Absent(AbsenceReason::NotAvailable)
    );
    let Presence::Present(country) = provider.lookup("8.9.9.9".parse().unwrap()).unwrap() else {
        panic!("fixture result")
    };
    assert_eq!(
        country.coordinates,
        Presence::Absent(AbsenceReason::NotAvailable)
    );
    assert_eq!(country.level, Presence::Present(GeoLevel::Country));
}

#[test]
fn ipv6_and_mapped_ipv4_are_supported() {
    let provider = provider("2001:4860::/32,US,,,,,country,\n8.8.8.0/24,US,,,,,country,\n");
    assert!(matches!(
        provider
            .lookup("2001:4860:4860::8888".parse().unwrap())
            .unwrap(),
        Presence::Present(_)
    ));
    let Presence::Present(mapped) = provider.lookup("::ffff:8.8.8.8".parse().unwrap()).unwrap()
    else {
        panic!("mapped fixture")
    };
    assert_eq!(mapped.address, "8.8.8.8".parse::<IpAddr>().unwrap());
}

#[test]
fn special_ranges_never_receive_an_invented_location() {
    let provider = provider("0.0.0.0/0,US,,,,,country,\n::/0,US,,,,,country,\n");
    for address in [
        "127.0.0.1",
        "192.168.1.1",
        "100.64.0.1",
        "192.0.2.1",
        "224.0.0.1",
        "::1",
        "fe80::1",
        "fc00::1",
        "2001:db8::1",
        "::ffff:10.0.0.1",
    ] {
        assert_eq!(
            provider.lookup(address.parse().unwrap()).unwrap(),
            Presence::Absent(AbsenceReason::PrivateAddress),
            "{address}"
        );
    }
    assert_eq!(
        MissingGeoProvider
            .lookup("8.8.8.8".parse().unwrap())
            .unwrap(),
        Presence::Absent(AbsenceReason::DatasetMissing)
    );
}

#[test]
fn malformed_rows_and_unbounded_input_are_rejected() {
    for row in [
        "8.8.8.0/24,US,,,NaN,1,city,\n",
        "8.8.8.0/33,US,,,,,country,\n",
        "8.8.8.0/24,US,,,1,,city,\n",
        "8.8.8.0/24,US,\"broken,,,,,\n",
    ] {
        assert!(
            CsvGeoProvider::from_reader(Cursor::new(format!("{HEADER}{row}")), "fixture", 10)
                .is_err()
        );
    }
    assert!(
        CsvGeoProvider::from_reader(
            Cursor::new(format!("{HEADER}{}", "x".repeat(20000))),
            "fixture",
            10
        )
        .is_err()
    );
    assert!(
        CsvGeoProvider::from_reader(
            Cursor::new(format!(
                "{HEADER}8.8.8.0/24,US,,,,,country,\n8.8.8.99/24,US,,,,,country,\n"
            )),
            "fixture",
            10
        )
        .is_err()
    );
    assert!(
        !Cidr {
            network: "8.8.8.0".parse().unwrap(),
            prefix: 250
        }
        .contains("8.8.8.8".parse().unwrap())
    );
}

struct Counted {
    calls: AtomicUsize,
}
impl GeoProvider for Counted {
    fn lookup(&self, _: IpAddr) -> Result<Presence<GeoLocation>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(Presence::Absent(AbsenceReason::NotAvailable))
    }
    fn dataset_revision(&self) -> &str {
        "test-counted"
    }
}

#[test]
fn negative_cache_is_bounded_and_lru_evicted() {
    let provider = CachingGeoProvider::new(
        Counted {
            calls: AtomicUsize::new(0),
        },
        2,
    )
    .unwrap();
    for address in ["8.8.8.8", "8.8.8.8", "9.9.9.9", "1.1.1.1", "8.8.8.8"] {
        provider.lookup(address.parse().unwrap()).unwrap();
    }
    let stats = provider.stats().unwrap();
    assert_eq!(stats.entries, 2);
    assert_eq!(stats.hits, 1);
    assert_eq!(stats.misses, 4);
}

fn snapshot_with_peer() -> SessionSnapshot {
    let mut snapshot = SessionSnapshot {
        id: SessionId(1),
        generation: 3,
        revision: Revision(5),
        ..Default::default()
    };
    snapshot.peers.push(PeerSnapshot {
        connection_id: ConnectionId(7),
        torrent_id: TorrentId(8),
        session_generation: 3,
        revision: Revision(5),
        endpoint: PeerEndpoint::Ip("8.8.8.8:6881".parse().unwrap()),
        transport: Transport::Tcp,
        source: DiscoverySource::Tracker,
        client: Presence::default(),
        download_rate: Presence::default(),
        upload_rate: Presence::default(),
        downloaded_bytes: 0,
        uploaded_bytes: 0,
        am_choking: Presence::default(),
        peer_choking: Presence::default(),
        am_interested: Presence::default(),
        peer_interested: Presence::default(),
        pending_requests: Presence::default(),
        queued_bytes: Presence::default(),
    });
    snapshot
}

#[test]
fn late_replies_cannot_resurrect_a_disconnected_or_previous_generation_peer() {
    let mut snapshot = snapshot_with_peer();
    let reply = GeoReply {
        request: GeoRequest::from_peer(&snapshot, &snapshot.peers[0]),
        location: Presence::Absent(AbsenceReason::DatasetMissing),
    };
    let mut locations = HashMap::new();
    apply_geo_replies(&snapshot, &mut locations, [reply.clone()]);
    assert_eq!(locations.len(), 1);
    snapshot.peers.clear();
    apply_geo_replies(&snapshot, &mut locations, [reply.clone()]);
    assert!(locations.is_empty());
    let mut snapshot = snapshot_with_peer();
    snapshot.generation = 4;
    snapshot.peers[0].session_generation = 4;
    apply_geo_replies(&snapshot, &mut locations, [reply]);
    assert!(locations.is_empty());
}

#[test]
fn async_queue_shutdown_and_i2p_absence_are_real_worker_behaviors() {
    let mut worker = AsyncGeoWorker::new(Arc::new(MissingGeoProvider), 4).unwrap();
    let snapshot = snapshot_with_peer();
    let mut request = GeoRequest::from_peer(&snapshot, &snapshot.peers[0]);
    request.endpoint = PeerEndpoint::I2p("example.b32.i2p".into());
    worker.try_request(request).unwrap();
    worker.shutdown().unwrap();
    let replies = worker.drain(10).unwrap();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].location,
        Presence::Absent(AbsenceReason::NonIpEndpoint)
    );
}

#[test]
fn ten_thousand_lookups_and_reconciliations_report_cost_without_speed_claims() {
    let provider = CachingGeoProvider::new(provider("8.0.0.0/8,US,,,,,country,\n"), 1024).unwrap();
    let start = Instant::now();
    for value in 0..10000_u32 {
        let address = IpAddr::V4((0x08000000 + value).into());
        std::hint::black_box(provider.lookup(address).unwrap());
    }
    let lookup_ms = start.elapsed().as_secs_f64() * 1000.0;
    let template = snapshot_with_peer();
    let mut snapshot = template.clone();
    snapshot.peers = (0..10000_u128)
        .map(|id| {
            let mut peer = template.peers[0].clone();
            peer.connection_id = ConnectionId(id);
            peer
        })
        .collect();
    let replies: Vec<_> = snapshot
        .peers
        .iter()
        .map(|peer| GeoReply {
            request: GeoRequest::from_peer(&snapshot, peer),
            location: Presence::Absent(AbsenceReason::DatasetMissing),
        })
        .collect();
    let start = Instant::now();
    let mut locations = HashMap::new();
    apply_geo_replies(&snapshot, &mut locations, replies);
    let reconcile_ms = start.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(locations.len(), 10000);
    assert!(provider.stats().unwrap().entries <= 1024);
    println!(
        "10k local CSV lookups: {lookup_ms:.3} ms; 10k peer reconciliations: {reconcile_ms:.3} ms (debug build, synthetic dataset, not engine/network benchmark)"
    );
}
