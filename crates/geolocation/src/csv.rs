use burstpeer_contracts::*;
use std::{collections::BTreeMap, io::BufRead, net::IpAddr, str::FromStr};

const MAX_LINE_BYTES: usize = 16 * 1024;
const HEADER: &str = "cidr,country_code,region,city,latitude,longitude,level,accuracy_radius_km";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cidr {
    pub network: IpAddr,
    pub prefix: u8,
}

impl FromStr for Cidr {
    type Err = AppError;
    fn from_str(value: &str) -> Result<Self> {
        let (address, prefix) = value
            .split_once('/')
            .ok_or_else(|| invalid("CIDR needs a prefix"))?;
        let address: IpAddr = address
            .parse()
            .map_err(|_| invalid("Invalid CIDR address"))?;
        let prefix: u8 = prefix.parse().map_err(|_| invalid("Invalid CIDR prefix"))?;
        let network = match address {
            IpAddr::V4(address) if prefix <= 32 => {
                let mask = if prefix == 0 {
                    0
                } else {
                    u32::MAX << (32 - prefix)
                };
                IpAddr::V4((u32::from(address) & mask).into())
            }
            IpAddr::V6(address) if prefix <= 128 => {
                let mask = if prefix == 0 {
                    0
                } else {
                    u128::MAX << (128 - prefix)
                };
                IpAddr::V6((u128::from(address) & mask).into())
            }
            _ => return Err(invalid("CIDR prefix exceeds address size")),
        };
        Ok(Self { network, prefix })
    }
}

impl Cidr {
    pub fn contains(self, address: IpAddr) -> bool {
        if self.prefix > if self.network.is_ipv4() { 32 } else { 128 } {
            return false;
        }
        match (self.network, address) {
            (IpAddr::V4(network), IpAddr::V4(address)) => {
                let mask = if self.prefix == 0 {
                    0
                } else {
                    u32::MAX << (32 - self.prefix)
                };
                u32::from(network) == u32::from(address) & mask
            }
            (IpAddr::V6(network), IpAddr::V6(address)) => {
                let mask = if self.prefix == 0 {
                    0
                } else {
                    u128::MAX << (128 - self.prefix)
                };
                u128::from(network) == u128::from(address) & mask
            }
            _ => false,
        }
    }
}

#[derive(Debug, Clone)]
struct Record {
    country: Presence<String>,
    region: Presence<String>,
    city: Presence<String>,
    coordinates: Presence<GeoCoordinates>,
    level: Presence<GeoLevel>,
    radius: Presence<u32>,
}

/// User-supplied local CSV. Coordinates are used exactly as supplied and are
/// never generated from a country label or substituted with random positions.
pub struct CsvGeoProvider {
    revision: String,
    records: BTreeMap<Cidr, Record>,
    source: String,
}

impl CsvGeoProvider {
    pub fn from_reader(
        mut reader: impl BufRead,
        revision: impl Into<String>,
        max_records: usize,
    ) -> Result<Self> {
        if max_records == 0 {
            return Err(invalid("Record limit must be positive"));
        }
        let mut line = Vec::new();
        read_line(&mut reader, &mut line)?;
        let first = std::str::from_utf8(&line).map_err(|_| invalid("Geo CSV must be UTF-8"))?;
        if first
            .trim_end_matches(['\r', '\n'])
            .trim_start_matches('\u{feff}')
            != HEADER
        {
            return Err(invalid("Unexpected Geo CSV header"));
        }
        let mut records = BTreeMap::new();
        loop {
            line.clear();
            if read_line(&mut reader, &mut line)? == 0 {
                break;
            }
            let line = std::str::from_utf8(&line)
                .map_err(|_| invalid("Geo CSV must be UTF-8"))?
                .trim_end_matches(['\r', '\n']);
            if line.trim().is_empty() {
                continue;
            }
            if records.len() >= max_records {
                return Err(AppError::new(
                    ErrorCode::ResourceLimit,
                    "Geo CSV record limit exceeded",
                ));
            }
            let cells = parse_cells(line)?;
            if cells.len() != 8 {
                return Err(invalid("Geo CSV row must have eight fields"));
            }
            let cidr: Cidr = cells[0].parse()?;
            let country = optional(&cells[1]);
            if !cells[1].is_empty()
                && (cells[1].len() != 2 || !cells[1].bytes().all(|v| v.is_ascii_uppercase()))
            {
                return Err(invalid("Country must be an uppercase two-letter code"));
            }
            let coordinates = match (cells[4].is_empty(), cells[5].is_empty()) {
                (true, true) => Presence::Absent(AbsenceReason::NotAvailable),
                (false, false) => Presence::Present(GeoCoordinates::new(
                    cells[4].parse().map_err(|_| invalid("Invalid latitude"))?,
                    cells[5].parse().map_err(|_| invalid("Invalid longitude"))?,
                )?),
                _ => {
                    return Err(invalid(
                        "Latitude and longitude must both be supplied or absent",
                    ));
                }
            };
            let level = match cells[6].as_str() {
                "" => Presence::Absent(AbsenceReason::NotAvailable),
                "country" => Presence::Present(GeoLevel::Country),
                "region" => Presence::Present(GeoLevel::Region),
                "city" => Presence::Present(GeoLevel::City),
                "network" => Presence::Present(GeoLevel::NetworkEstimate),
                _ => return Err(invalid("Invalid geographic level")),
            };
            let radius = if cells[7].is_empty() {
                Presence::Absent(AbsenceReason::NotAvailable)
            } else {
                Presence::Present(
                    cells[7]
                        .parse()
                        .map_err(|_| invalid("Invalid accuracy radius"))?,
                )
            };
            let record = Record {
                country,
                region: optional(&cells[2]),
                city: optional(&cells[3]),
                coordinates,
                level,
                radius,
            };
            if records.insert(cidr, record).is_some() {
                return Err(invalid("Duplicate normalized CIDR"));
            }
        }
        let revision = revision.into();
        if revision.trim().is_empty() || revision.len() > 256 {
            return Err(invalid("Dataset revision must be present and bounded"));
        }
        Ok(Self {
            revision,
            records,
            source: "user-local-csv".into(),
        })
    }

    pub fn record_count(&self) -> usize {
        self.records.len()
    }

    fn record_for(&self, address: IpAddr) -> Option<&Record> {
        // Fixed address width bounds this search to 33 or 129 tree lookups.
        let bits = if address.is_ipv4() { 32 } else { 128 };
        for prefix in (0..=bits).rev() {
            let network = match address {
                IpAddr::V4(value) => IpAddr::V4(
                    (u32::from(value)
                        & if prefix == 0 {
                            0
                        } else {
                            u32::MAX << (32 - prefix)
                        })
                    .into(),
                ),
                IpAddr::V6(value) => IpAddr::V6(
                    (u128::from(value)
                        & if prefix == 0 {
                            0
                        } else {
                            u128::MAX << (128 - prefix)
                        })
                    .into(),
                ),
            };
            if let Some(record) = self.records.get(&Cidr { network, prefix }) {
                return Some(record);
            }
        }
        None
    }
}

impl GeoProvider for CsvGeoProvider {
    fn lookup(&self, address: IpAddr) -> Result<Presence<GeoLocation>> {
        let address = match address {
            IpAddr::V6(a) => a.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(address),
            _ => address,
        };
        if !crate::is_public_address(address) {
            return Ok(Presence::Absent(AbsenceReason::PrivateAddress));
        }
        let Some(record) = self.record_for(address) else {
            return Ok(Presence::Absent(AbsenceReason::NotAvailable));
        };
        Ok(Presence::Present(GeoLocation {
            address,
            country_code: record.country.clone(),
            region: record.region.clone(),
            city: record.city.clone(),
            coordinates: record.coordinates.clone(),
            level: record.level.clone(),
            accuracy_radius_km: record.radius.clone(),
            source: self.source.clone(),
            dataset_revision: self.revision.clone(),
        }))
    }
    fn dataset_revision(&self) -> &str {
        &self.revision
    }
}

pub struct MissingGeoProvider;
impl GeoProvider for MissingGeoProvider {
    fn lookup(&self, address: IpAddr) -> Result<Presence<GeoLocation>> {
        Ok(Presence::Absent(if crate::is_public_address(address) {
            AbsenceReason::DatasetMissing
        } else {
            AbsenceReason::PrivateAddress
        }))
    }
    fn dataset_revision(&self) -> &str {
        "none"
    }
}

fn optional(value: &str) -> Presence<String> {
    if value.is_empty() {
        Presence::Absent(AbsenceReason::NotAvailable)
    } else {
        Presence::Present(value.to_string())
    }
}

fn invalid(message: &str) -> AppError {
    AppError::new(ErrorCode::InvalidInput, message)
}

pub(crate) fn read_line(reader: &mut impl BufRead, output: &mut Vec<u8>) -> Result<usize> {
    // take prevents an untrusted single line from causing unbounded allocation.
    let read =
        std::io::Read::take(reader, (MAX_LINE_BYTES + 1) as u64).read_until(b'\n', output)?;
    if read > MAX_LINE_BYTES {
        return Err(AppError::new(
            ErrorCode::ResourceLimit,
            "Geo CSV line limit exceeded",
        ));
    }
    Ok(read)
}

pub(crate) fn parse_cells(line: &str) -> Result<Vec<String>> {
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars().peekable();
    let mut quoted = false;
    let mut closed = false;
    while let Some(value) = chars.next() {
        if value == '"' {
            if quoted {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    current.push('"');
                } else {
                    quoted = false;
                    closed = true;
                }
            } else if current.is_empty() && !closed {
                quoted = true;
            } else {
                return Err(invalid("Malformed CSV quote"));
            }
        } else if value == ',' && !quoted {
            cells.push(std::mem::take(&mut current));
            closed = false;
        } else if closed {
            return Err(invalid("Unexpected data after closing CSV quote"));
        } else if value.is_control() {
            return Err(invalid(
                "Control characters are not allowed in Geo CSV fields",
            ));
        } else {
            current.push(value);
        }
    }
    if quoted {
        return Err(invalid("Unterminated CSV quote"));
    }
    cells.push(current);
    Ok(cells)
}
