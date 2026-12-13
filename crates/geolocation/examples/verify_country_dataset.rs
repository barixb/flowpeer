//! Offline qualification of the actual installed country database. No network
//! request or host/user address lookup is performed.
use burstpeer_contracts::*;
use burstpeer_geolocation::*;
use std::{fs::File, io::BufReader, time::Instant};

fn main() -> Result<()> {
    let path = std::env::args().nth(1).ok_or_else(|| {
        AppError::new(
            ErrorCode::InvalidInput,
            "Expected local DB-IP Country Lite CSV path",
        )
    })?;
    let started = Instant::now();
    let provider = DbIpCountryProvider::from_reader(
        BufReader::new(File::open(path)?),
        "installed-country-dataset",
        1_000_000,
    )?;
    println!(
        "{{\"dataset_load\":\"PASS\",\"elapsed_ms\":{}}}",
        started.elapsed().as_millis()
    );
    for ip in ["8.8.8.8", "1.1.1.1", "2001:4860:4860::8888"] {
        let Presence::Present(location) = provider.lookup(ip.parse().expect("literal address"))?
        else {
            return Err(AppError::new(
                ErrorCode::Integrity,
                "Actual country dataset did not cover a qualification address",
            ));
        };
        assert_eq!(
            location.coordinates,
            Presence::Absent(AbsenceReason::NotAvailable)
        );
        assert_eq!(location.level, Presence::Present(GeoLevel::Country));
        let Presence::Present(country) = location.country_code else {
            return Err(AppError::new(ErrorCode::Integrity, "Country code absent"));
        };
        println!(
            "{{\"address\":\"{ip}\",\"country\":\"{country}\",\"level\":\"country\",\"city_coordinates\":null}}"
        );
    }
    assert_eq!(
        provider.lookup("127.0.0.1".parse().unwrap())?,
        Presence::Absent(AbsenceReason::PrivateAddress)
    );
    println!("{{\"private_ip_exclusion\":\"PASS\"}}");
    Ok(())
}
