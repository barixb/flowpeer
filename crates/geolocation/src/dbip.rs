//! Offline DB-IP Country Lite CSV range reader. Country-level results do not
//! imply city coordinates; the view may use a clearly labelled country anchor.
use burstpeer_contracts::*;
use std::{io::BufRead, net::IpAddr};

struct Range {
    start: u128,
    end: u128,
    country: [u8; 2],
}
pub struct DbIpCountryProvider {
    v4: Vec<Range>,
    v6: Vec<Range>,
    revision: String,
}
fn invalid(message: &str) -> AppError {
    AppError::new(ErrorCode::InvalidInput, message)
}
impl DbIpCountryProvider {
    pub fn from_reader(
        mut reader: impl BufRead,
        revision: impl Into<String>,
        max_records: usize,
    ) -> Result<Self> {
        let mut provider = Self {
            v4: Vec::new(),
            v6: Vec::new(),
            revision: revision.into(),
        };
        let mut line = Vec::new();
        let mut count = 0;
        loop {
            line.clear();
            // Bound every line before allocating its complete contents.
            if super::csv::read_line(&mut reader, &mut line)? == 0 {
                break;
            }
            if line.len() > 1024 {
                return Err(invalid("DB-IP CSV line exceeds limit"));
            }
            let line = std::str::from_utf8(&line)
                .map_err(|_| invalid("DB-IP CSV must be UTF-8"))?
                .trim();
            if line.is_empty() {
                continue;
            }
            if count >= max_records {
                return Err(AppError::new(
                    ErrorCode::ResourceLimit,
                    "DB-IP range limit exceeded",
                ));
            }
            let cells = super::csv::parse_cells(line)?;
            if cells.len() != 3 {
                return Err(invalid(
                    "DB-IP country row requires start IP, end IP and country code",
                ));
            }
            let start: IpAddr = cells[0]
                .parse()
                .map_err(|_| invalid("Invalid DB-IP range start"))?;
            let end: IpAddr = cells[1]
                .parse()
                .map_err(|_| invalid("Invalid DB-IP range end"))?;
            if start.is_ipv4() != end.is_ipv4()
                || cells[2].len() != 2
                || !cells[2].bytes().all(|c| c.is_ascii_uppercase())
            {
                return Err(invalid("Invalid DB-IP address family or country code"));
            }
            let (start_value, end_value, ranges) = match (start, end) {
                (IpAddr::V4(a), IpAddr::V4(b)) => {
                    (u32::from(a) as u128, u32::from(b) as u128, &mut provider.v4)
                }
                (IpAddr::V6(a), IpAddr::V6(b)) => (u128::from(a), u128::from(b), &mut provider.v6),
                _ => unreachable!(),
            };
            if start_value > end_value || ranges.last().is_some_and(|last| last.end >= start_value)
            {
                return Err(invalid(
                    "DB-IP ranges must be ordered and disjoint within each address family",
                ));
            }
            ranges.push(Range {
                start: start_value,
                end: end_value,
                country: [cells[2].as_bytes()[0], cells[2].as_bytes()[1]],
            });
            count += 1;
        }
        if count == 0 {
            return Err(invalid("DB-IP dataset contains no ranges"));
        }
        Ok(provider)
    }
}
impl GeoProvider for DbIpCountryProvider {
    fn lookup(&self, address: IpAddr) -> Result<Presence<GeoLocation>> {
        let address = match address {
            IpAddr::V6(a) => a.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(address),
            _ => address,
        };
        if !crate::is_public_address(address) {
            return Ok(Presence::Absent(AbsenceReason::PrivateAddress));
        }
        let (ranges, value) = match address {
            IpAddr::V4(a) => (&self.v4, u32::from(a) as u128),
            IpAddr::V6(a) => (&self.v6, u128::from(a)),
        };
        let index = ranges.partition_point(|range| range.start <= value);
        let Some(range) = index
            .checked_sub(1)
            .and_then(|i| ranges.get(i))
            .filter(|range| value <= range.end)
        else {
            return Ok(Presence::Absent(AbsenceReason::NotAvailable));
        };
        Ok(Presence::Present(GeoLocation {
            address,
            country_code: Presence::Present(
                String::from_utf8(range.country.to_vec()).expect("validated ASCII"),
            ),
            region: Presence::Absent(AbsenceReason::NotAvailable),
            city: Presence::Absent(AbsenceReason::NotAvailable),
            coordinates: Presence::Absent(AbsenceReason::NotAvailable),
            level: Presence::Present(GeoLevel::Country),
            accuracy_radius_km: Presence::Absent(AbsenceReason::NotAvailable),
            source: "DB-IP Country Lite · https://db-ip.com · CC BY 4.0".into(),
            dataset_revision: self.revision.clone(),
        }))
    }
    fn dataset_revision(&self) -> &str {
        &self.revision
    }
}
