//! Original block admission and upload slot policy. Hash validation and transport
//! execution belong to the engine: a selected block is not a verified block.
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub type PeerId = u128;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ControlError {
    InvalidLayout(&'static str),
    InvalidParameter(&'static str),
    UnknownPiece(u32),
    UnknownFile(u32),
    UnknownBlock,
    UnexpectedBlock,
    AlreadyReceived,
    IncompletePiece,
    ClockWentBackwards,
    DuplicatePeer,
}
impl fmt::Display for ControlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for ControlError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct BlockKey {
    pub piece: u32,
    pub offset: u32,
    pub length: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileSelection {
    pub id: u32,
    pub offset: u64,
    pub length: u64,
    pub selected: bool,
    pub priority: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PickerStrategy {
    RarestFirst,
    Sequential,
    /// Blocks inside this window are preferred, then rarest-first outside it.
    SequentialWindow {
        first_piece: u32,
        piece_count: u32,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PickerConfig {
    pub strategy: PickerStrategy,
    pub max_in_flight_per_peer: usize,
    pub endgame_remaining_blocks: usize,
    pub endgame_max_duplicates: usize,
    pub endgame_duplicate_after_nanoseconds: u64,
}

impl Default for PickerConfig {
    fn default() -> Self {
        Self {
            strategy: PickerStrategy::RarestFirst,
            max_in_flight_per_peer: 32,
            endgame_remaining_blocks: 16,
            endgame_max_duplicates: 2,
            endgame_duplicate_after_nanoseconds: 500_000_000,
        }
    }
}

impl PickerConfig {
    pub fn validate(&self) -> Result<(), ControlError> {
        if self.max_in_flight_per_peer == 0 {
            return Err(ControlError::InvalidParameter("max_in_flight_per_peer"));
        }
        if !(1..=32).contains(&self.endgame_max_duplicates) {
            return Err(ControlError::InvalidParameter("endgame_max_duplicates"));
        }
        if let PickerStrategy::SequentialWindow { piece_count: 0, .. } = self.strategy {
            return Err(ControlError::InvalidParameter("sequential window"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileAccounting {
    pub file_id: u32,
    pub bytes: u64,
    pub selected: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlockAccounting {
    pub wire_payload_bytes: u64,
    /// Sum is <= wire bytes. A shared piece never double-counts its traffic.
    pub files: Vec<FileAccounting>,
    pub padding_bytes: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlockRequest {
    pub block: BlockKey,
    pub duplicate: bool,
    pub accounting: BlockAccounting,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompletionConflict {
    pub piece: u32,
    pub selected_files: Vec<u32>,
}

pub type CancelledRequest = (PeerId, BlockKey);
pub type ExclusionOutcome = (Option<CompletionConflict>, Vec<CancelledRequest>);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReceiveOutcome {
    pub cancel_duplicate_peers: Vec<PeerId>,
    pub piece_ready_for_hash: bool,
}

#[derive(Clone, Debug)]
struct Block {
    key: BlockKey,
    received: bool,
    in_flight: BTreeMap<PeerId, u64>,
}

#[derive(Clone, Debug)]
struct Piece {
    index: u32,
    availability: u32,
    excluded: bool,
    pinned: bool,
    priority_override: Option<u8>,
    deadline: Option<u64>,
    verified: bool,
    blocks: Vec<Block>,
    selected_files: Vec<u32>,
}

pub struct PiecePicker {
    piece_length: u32,
    total_length: u64,
    files: BTreeMap<u32, FileSelection>,
    ranges: BTreeMap<u64, u32>,
    pieces: Vec<Piece>,
    config: PickerConfig,
    now: u64,
}

impl PiecePicker {
    /// Input file ranges may contain padding gaps but may not overlap. The caller
    /// bounds metainfo size before constructing this in-memory working set.
    pub fn new(
        piece_length: u32,
        block_length: u32,
        total_length: u64,
        files: Vec<FileSelection>,
        config: PickerConfig,
        maximum_pieces: usize,
    ) -> Result<Self, ControlError> {
        config.validate()?;
        if piece_length == 0 || block_length == 0 || block_length > piece_length {
            return Err(ControlError::InvalidLayout("piece/block size"));
        }
        let piece_count = total_length.div_ceil(u64::from(piece_length));
        if piece_count > maximum_pieces as u64 || piece_count > u64::from(u32::MAX) {
            return Err(ControlError::InvalidLayout("piece count resource limit"));
        }
        // A separate count prevents tiny-block metainfo from allocating unlimited
        // per-block state even with a small piece count.
        let blocks_per_piece = u64::from(piece_length).div_ceil(u64::from(block_length));
        if piece_count.saturating_mul(blocks_per_piece) > 4_000_000 {
            return Err(ControlError::InvalidLayout("block count resource limit"));
        }
        let mut ordered = files;
        ordered.sort_by_key(|file| (file.offset, file.length, file.id));
        let mut end = 0;
        let mut file_map = BTreeMap::new();
        for file in ordered {
            let file_end = file
                .offset
                .checked_add(file.length)
                .ok_or(ControlError::InvalidLayout("file range overflow"))?;
            if (file.length > 0 && file.offset < end) || file_end > total_length {
                return Err(ControlError::InvalidLayout(
                    "overlapping/out-of-range files",
                ));
            }
            end = end.max(file_end);
            if file_map.insert(file.id, file).is_some() {
                return Err(ControlError::InvalidLayout("duplicate file ID"));
            }
        }
        let mut pieces = Vec::with_capacity(piece_count as usize);
        for index in 0..piece_count as u32 {
            let length = (total_length - u64::from(index) * u64::from(piece_length))
                .min(u64::from(piece_length)) as u32;
            let mut blocks =
                Vec::with_capacity(u64::from(length).div_ceil(u64::from(block_length)) as usize);
            let mut offset = 0;
            while offset < length {
                let length = block_length.min(length - offset);
                blocks.push(Block {
                    key: BlockKey {
                        piece: index,
                        offset,
                        length,
                    },
                    received: false,
                    in_flight: BTreeMap::new(),
                });
                offset += length;
            }
            pieces.push(Piece {
                index,
                availability: 0,
                excluded: false,
                pinned: false,
                priority_override: None,
                deadline: None,
                verified: false,
                blocks,
                selected_files: Vec::new(),
            });
        }
        let mut ranges = BTreeMap::new();
        for file in file_map.values().filter(|file| file.length > 0) {
            ranges.insert(file.offset, file.id);
            if file.selected {
                let first = file.offset / u64::from(piece_length);
                let last = (file.offset + file.length - 1) / u64::from(piece_length);
                for index in first..=last {
                    pieces[index as usize].selected_files.push(file.id);
                }
            }
        }
        Ok(Self {
            piece_length,
            total_length,
            files: file_map,
            ranges,
            pieces,
            config,
            now: 0,
        })
    }

    pub fn set_config(&mut self, config: PickerConfig) -> Result<(), ControlError> {
        config.validate()?;
        self.config = config;
        Ok(())
    }
    pub fn set_availability(
        &mut self,
        piece: u32,
        observed_peers: u32,
    ) -> Result<(), ControlError> {
        self.piece_mut(piece)?.availability = observed_peers;
        Ok(())
    }
    pub fn set_piece_preferences(
        &mut self,
        piece: u32,
        priority: Option<u8>,
        pinned: bool,
        deadline_nanoseconds: Option<u64>,
    ) -> Result<(), ControlError> {
        let state = self.piece_mut(piece)?;
        state.priority_override = priority;
        state.pinned = pinned;
        state.deadline = deadline_nanoseconds;
        Ok(())
    }
    pub fn set_file_selection(
        &mut self,
        file_id: u32,
        selected: bool,
        priority: u8,
    ) -> Result<Vec<(PeerId, BlockKey)>, ControlError> {
        let file = self
            .files
            .get_mut(&file_id)
            .ok_or(ControlError::UnknownFile(file_id))?;
        file.selected = selected;
        file.priority = priority;
        let (offset, length) = (file.offset, file.length);
        let mut canceled = Vec::new();
        if length > 0 {
            let first = offset / u64::from(self.piece_length);
            let last = (offset + length - 1) / u64::from(self.piece_length);
            for index in first..=last {
                let piece = &mut self.pieces[index as usize];
                piece.selected_files.retain(|id| *id != file_id);
                if selected {
                    piece.selected_files.push(file_id);
                }
                if !self.wanted(&self.pieces[index as usize]) {
                    canceled.extend(self.cancel_piece_requests(index as u32));
                }
            }
        }
        Ok(canceled)
    }
    pub fn exclude_piece(
        &mut self,
        piece: u32,
        excluded: bool,
    ) -> Result<ExclusionOutcome, ControlError> {
        self.piece_mut(piece)?.excluded = excluded;
        let conflict = if excluded {
            let files = self.selected_files_for_piece(piece);
            if files.is_empty() {
                None
            } else {
                Some(CompletionConflict {
                    piece,
                    selected_files: files,
                })
            }
        } else {
            None
        };
        let canceled = if excluded {
            self.cancel_piece_requests(piece)
        } else {
            Vec::new()
        };
        Ok((conflict, canceled))
    }

    fn piece_mut(&mut self, index: u32) -> Result<&mut Piece, ControlError> {
        self.pieces
            .get_mut(index as usize)
            .ok_or(ControlError::UnknownPiece(index))
    }
    fn range(&self, index: u32) -> (u64, u64) {
        let start = u64::from(index) * u64::from(self.piece_length);
        (
            start,
            start
                .saturating_add(u64::from(self.piece_length))
                .min(self.total_length),
        )
    }
    fn selected_files_for_piece(&self, index: u32) -> Vec<u32> {
        self.pieces[index as usize].selected_files.clone()
    }
    fn wanted(&self, piece: &Piece) -> bool {
        !piece.excluded && !piece.selected_files.is_empty()
    }
    fn priority(&self, piece: &Piece) -> u8 {
        piece.priority_override.unwrap_or_else(|| {
            piece
                .selected_files
                .iter()
                .filter_map(|id| self.files.get(id))
                .map(|file| file.priority)
                .max()
                .unwrap_or(0)
        })
    }
    fn cancel_piece_requests(&mut self, piece: u32) -> Vec<(PeerId, BlockKey)> {
        let mut canceled = Vec::new();
        for block in &mut self.pieces[piece as usize].blocks {
            canceled.extend(block.in_flight.keys().map(|peer| (*peer, block.key)));
            block.in_flight.clear();
        }
        canceled
    }
    fn advance(&mut self, now: u64) -> Result<(), ControlError> {
        if now < self.now {
            return Err(ControlError::ClockWentBackwards);
        }
        self.now = now;
        Ok(())
    }

    /// Reserves a block in picker state. Acquire bandwidth/quota BEFORE writing
    /// Request to the wire; cancel_request if that admission is denied.
    pub fn next_request(
        &mut self,
        peer: PeerId,
        available_pieces: &BTreeSet<u32>,
        now_nanoseconds: u64,
    ) -> Result<Option<BlockRequest>, ControlError> {
        self.advance(now_nanoseconds)?;
        let in_flight = self
            .pieces
            .iter()
            .flat_map(|piece| &piece.blocks)
            .filter(|block| block.in_flight.contains_key(&peer))
            .count();
        if in_flight >= self.config.max_in_flight_per_peer {
            return Ok(None);
        }
        let remaining = self
            .pieces
            .iter()
            .filter(|piece| self.wanted(piece))
            .flat_map(|piece| &piece.blocks)
            .filter(|block| !block.received)
            .count();
        let endgame = remaining <= self.config.endgame_remaining_blocks;
        let mut candidate = None;
        for piece in &self.pieces {
            if piece.verified || !self.wanted(piece) || !available_pieces.contains(&piece.index) {
                continue;
            }
            for block in &piece.blocks {
                if block.received || block.in_flight.contains_key(&peer) {
                    continue;
                }
                let duplicate = !block.in_flight.is_empty();
                if duplicate {
                    let oldest = block.in_flight.values().min().copied().expect("nonempty");
                    if !endgame
                        || block.in_flight.len() >= self.config.endgame_max_duplicates
                        || now_nanoseconds - oldest
                            < self.config.endgame_duplicate_after_nanoseconds
                    {
                        continue;
                    }
                }
                let strategy_order = match self.config.strategy {
                    PickerStrategy::RarestFirst => (0, piece.availability, piece.index),
                    PickerStrategy::Sequential => (0, piece.index, piece.index),
                    PickerStrategy::SequentialWindow {
                        first_piece,
                        piece_count,
                    } => {
                        let inside = piece.index >= first_piece
                            && u64::from(piece.index)
                                < u64::from(first_piece) + u64::from(piece_count);
                        (
                            if inside { 0 } else { 1 },
                            if inside {
                                piece.index
                            } else {
                                piece.availability
                            },
                            piece.index,
                        )
                    }
                };
                // Fresh requests precede duplicates. Deadlines beat preference,
                // exclusions have already removed uncompletable candidates.
                let key = (
                    duplicate,
                    piece.deadline.is_none(),
                    piece.deadline.unwrap_or(u64::MAX),
                    !piece.pinned,
                    u8::MAX - self.priority(piece),
                    strategy_order,
                    block.key.offset,
                );
                if candidate.as_ref().is_none_or(|(best, _, _)| key < *best) {
                    candidate = Some((key, block.key, duplicate));
                }
            }
        }
        let Some((_, block_key, duplicate)) = candidate else {
            return Ok(None);
        };
        let accounting = self.accounting(block_key)?;
        let state = self.block_mut(block_key)?;
        state.in_flight.insert(peer, now_nanoseconds);
        Ok(Some(BlockRequest {
            block: block_key,
            duplicate,
            accounting,
        }))
    }

    fn block_mut(&mut self, key: BlockKey) -> Result<&mut Block, ControlError> {
        self.piece_mut(key.piece)?
            .blocks
            .iter_mut()
            .find(|block| block.key == key)
            .ok_or(ControlError::UnknownBlock)
    }
    pub fn cancel_request(&mut self, peer: PeerId, key: BlockKey) -> Result<bool, ControlError> {
        Ok(self.block_mut(key)?.in_flight.remove(&peer).is_some())
    }
    pub fn disconnect_peer(&mut self, peer: PeerId) -> Vec<BlockKey> {
        let mut canceled = Vec::new();
        for block in self.pieces.iter_mut().flat_map(|piece| &mut piece.blocks) {
            if block.in_flight.remove(&peer).is_some() {
                canceled.push(block.key);
            }
        }
        canceled
    }
    pub fn expire_requests(
        &mut self,
        now_nanoseconds: u64,
        timeout_nanoseconds: u64,
    ) -> Result<Vec<(PeerId, BlockKey)>, ControlError> {
        if timeout_nanoseconds == 0 {
            return Err(ControlError::InvalidParameter("request timeout"));
        }
        self.advance(now_nanoseconds)?;
        let mut expired = Vec::new();
        for block in self.pieces.iter_mut().flat_map(|piece| &mut piece.blocks) {
            let peers: Vec<_> = block
                .in_flight
                .iter()
                .filter(|(_, since)| now_nanoseconds - **since >= timeout_nanoseconds)
                .map(|(peer, _)| *peer)
                .collect();
            for peer in peers {
                block.in_flight.remove(&peer);
                expired.push((peer, block.key));
            }
        }
        Ok(expired)
    }
    pub fn received(
        &mut self,
        peer: PeerId,
        key: BlockKey,
    ) -> Result<ReceiveOutcome, ControlError> {
        let block = self.block_mut(key)?;
        if block.received {
            return Err(ControlError::AlreadyReceived);
        }
        if block.in_flight.remove(&peer).is_none() {
            return Err(ControlError::UnexpectedBlock);
        }
        block.received = true;
        let cancel_duplicate_peers = block.in_flight.keys().copied().collect();
        block.in_flight.clear();
        let piece_ready_for_hash = self.pieces[key.piece as usize]
            .blocks
            .iter()
            .all(|block| block.received);
        Ok(ReceiveOutcome {
            cancel_duplicate_peers,
            piece_ready_for_hash,
        })
    }
    /// Must be called with the outcome of an independent cryptographic check by
    /// the engine. A false result resets the entire piece for safe retransmission.
    pub fn apply_hash_result(&mut self, piece: u32, valid: bool) -> Result<(), ControlError> {
        let state = self.piece_mut(piece)?;
        if valid && !state.blocks.iter().all(|block| block.received) {
            return Err(ControlError::IncompletePiece);
        }
        state.verified = valid;
        if !valid {
            for block in &mut state.blocks {
                block.received = false;
                block.in_flight.clear();
            }
        }
        Ok(())
    }
    pub fn verified_bytes(&self) -> u64 {
        self.pieces
            .iter()
            .filter(|piece| piece.verified)
            .flat_map(|piece| &piece.blocks)
            .map(|block| u64::from(block.key.length))
            .sum()
    }
    pub fn selected_verified_bytes(&self) -> u64 {
        let mut total = 0;
        for file in self
            .files
            .values()
            .filter(|file| file.selected && file.length > 0)
        {
            let first = file.offset / u64::from(self.piece_length);
            let last = (file.offset + file.length - 1) / u64::from(self.piece_length);
            for index in first..=last {
                if self.pieces[index as usize].verified {
                    let (start, end) = self.range(index as u32);
                    total += overlap_length(start, end, file.offset, file.offset + file.length);
                }
            }
        }
        total
    }
    pub fn accounting(&self, key: BlockKey) -> Result<BlockAccounting, ControlError> {
        let piece = self
            .pieces
            .get(key.piece as usize)
            .ok_or(ControlError::UnknownPiece(key.piece))?;
        if !piece.blocks.iter().any(|block| block.key == key) {
            return Err(ControlError::UnknownBlock);
        }
        let start = u64::from(key.piece) * u64::from(self.piece_length) + u64::from(key.offset);
        let end = start + u64::from(key.length);
        let mut files = Vec::new();
        let mut assigned = 0;
        let lower = self
            .ranges
            .range(..=start)
            .next_back()
            .map(|(offset, _)| *offset)
            .unwrap_or(0);
        for (_, file_id) in self.ranges.range(lower..end) {
            let file = &self.files[file_id];
            let bytes = overlap_length(start, end, file.offset, file.offset + file.length);
            if bytes > 0 {
                files.push(FileAccounting {
                    file_id: file.id,
                    bytes,
                    selected: file.selected,
                });
                assigned += bytes;
            }
        }
        Ok(BlockAccounting {
            wire_payload_bytes: u64::from(key.length),
            files,
            padding_bytes: u64::from(key.length) - assigned,
        })
    }
}

fn overlap_length(a: u64, b: u64, c: u64, d: u64) -> u64 {
    b.min(d).saturating_sub(a.max(c))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UploadMode {
    Downloading,
    Seeding,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadPeer {
    pub id: PeerId,
    pub interested: bool,
    pub banned: bool,
    pub budget_allowed: bool,
    pub weight: u16,
    pub recent_download_bytes_per_second: u64,
    pub uploaded_bytes: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadSlotConfig {
    pub regular_slots: u16,
    pub optimistic_slot: bool,
    pub optimistic_interval_nanoseconds: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadDecision {
    pub unchoke: Vec<PeerId>,
    pub choke: Vec<PeerId>,
    pub optimistic_peer: Option<PeerId>,
}

pub struct UploadSlots {
    config: UploadSlotConfig,
    optimistic_peer: Option<PeerId>,
    last_rotated: Option<u64>,
    last_cursor: Option<PeerId>,
    now: u64,
}

impl UploadSlots {
    pub fn new(config: UploadSlotConfig) -> Result<Self, ControlError> {
        if config.optimistic_slot && config.optimistic_interval_nanoseconds == 0 {
            return Err(ControlError::InvalidParameter("optimistic interval"));
        }
        Ok(Self {
            config,
            optimistic_peer: None,
            last_rotated: None,
            last_cursor: None,
            now: 0,
        })
    }
    pub fn reconfigure(&mut self, config: UploadSlotConfig) -> Result<(), ControlError> {
        if config.optimistic_slot && config.optimistic_interval_nanoseconds == 0 {
            return Err(ControlError::InvalidParameter("optimistic interval"));
        }
        self.config = config;
        self.optimistic_peer = None;
        self.last_rotated = None;
        Ok(())
    }
    pub fn select(
        &mut self,
        peers: &[UploadPeer],
        mode: UploadMode,
        now_nanoseconds: u64,
    ) -> Result<UploadDecision, ControlError> {
        if now_nanoseconds < self.now {
            return Err(ControlError::ClockWentBackwards);
        }
        let mut seen = BTreeSet::new();
        for peer in peers {
            if !seen.insert(peer.id) {
                return Err(ControlError::DuplicatePeer);
            }
            if !(1..=1024).contains(&peer.weight) {
                return Err(ControlError::InvalidParameter("peer weight"));
            }
        }
        self.now = now_nanoseconds;
        let mut eligible: Vec<_> = peers
            .iter()
            .filter(|peer| peer.interested && !peer.banned && peer.budget_allowed)
            .collect();
        eligible.sort_by(|a, b| {
            let order = match mode {
                UploadMode::Downloading => (u128::from(b.recent_download_bytes_per_second)
                    * u128::from(b.weight))
                .cmp(&(u128::from(a.recent_download_bytes_per_second) * u128::from(a.weight))),
                UploadMode::Seeding => (u128::from(a.uploaded_bytes) * u128::from(b.weight))
                    .cmp(&(u128::from(b.uploaded_bytes) * u128::from(a.weight))),
            };
            order.then(a.id.cmp(&b.id))
        });
        let mut selected: BTreeSet<_> = eligible
            .iter()
            .take(usize::from(self.config.regular_slots))
            .map(|peer| peer.id)
            .collect();
        let mut remainder: Vec<_> = eligible
            .iter()
            .filter(|peer| !selected.contains(&peer.id))
            .map(|peer| peer.id)
            .collect();
        remainder.sort_unstable();
        if self.config.optimistic_slot && !remainder.is_empty() {
            let expired = self.last_rotated.is_none_or(|last| {
                now_nanoseconds - last >= self.config.optimistic_interval_nanoseconds
            });
            let still_eligible = self
                .optimistic_peer
                .is_some_and(|id| remainder.contains(&id));
            if expired || !still_eligible {
                let next = self
                    .last_cursor
                    .and_then(|cursor| remainder.iter().copied().find(|id| *id > cursor))
                    .unwrap_or(remainder[0]);
                self.optimistic_peer = Some(next);
                self.last_cursor = Some(next);
                self.last_rotated = Some(now_nanoseconds);
            }
            selected.insert(self.optimistic_peer.expect("set optimistic peer"));
        } else {
            self.optimistic_peer = None;
            self.last_rotated = None;
        }
        Ok(UploadDecision {
            unchoke: selected.iter().copied().collect(),
            choke: peers
                .iter()
                .filter(|peer| !selected.contains(&peer.id))
                .map(|peer| peer.id)
                .collect(),
            optimistic_peer: self.optimistic_peer,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn picker() -> PiecePicker {
        PiecePicker::new(
            8,
            4,
            24,
            vec![
                FileSelection {
                    id: 1,
                    offset: 0,
                    length: 10,
                    selected: true,
                    priority: 1,
                },
                FileSelection {
                    id: 2,
                    offset: 10,
                    length: 14,
                    selected: true,
                    priority: 1,
                },
            ],
            PickerConfig::default(),
            100,
        )
        .unwrap()
    }
    fn available() -> BTreeSet<u32> {
        [0, 1, 2].into_iter().collect()
    }

    #[test]
    fn rarest_deadline_and_exclusion_precedence_are_enforced() {
        let mut picker = picker();
        picker.set_availability(0, 5).unwrap();
        picker.set_availability(1, 1).unwrap();
        picker.set_availability(2, 3).unwrap();
        let request = picker.next_request(1, &available(), 0).unwrap().unwrap();
        assert_eq!(request.block.piece, 1);
        picker.cancel_request(1, request.block).unwrap();
        picker
            .set_piece_preferences(2, Some(0), false, Some(100))
            .unwrap();
        let request = picker.next_request(1, &available(), 0).unwrap().unwrap();
        assert_eq!(request.block.piece, 2);
        let (conflict, canceled) = picker.exclude_piece(2, true).unwrap();
        assert_eq!(conflict.unwrap().selected_files, vec![2]);
        assert_eq!(canceled, vec![(1, request.block)]);
        assert_ne!(
            picker
                .next_request(1, &available(), 0)
                .unwrap()
                .unwrap()
                .block
                .piece,
            2
        );
    }

    #[test]
    fn shared_piece_accounting_is_once_and_selection_cancels_only_unwanted() {
        let mut picker = picker();
        let key = BlockKey {
            piece: 1,
            offset: 0,
            length: 4,
        };
        let accounting = picker.accounting(key).unwrap();
        assert_eq!(accounting.wire_payload_bytes, 4);
        assert_eq!(
            accounting.files,
            vec![
                FileAccounting {
                    file_id: 1,
                    bytes: 2,
                    selected: true
                },
                FileAccounting {
                    file_id: 2,
                    bytes: 2,
                    selected: true
                }
            ]
        );
        assert_eq!(accounting.padding_bytes, 0);
        picker
            .set_config(PickerConfig {
                strategy: PickerStrategy::Sequential,
                ..Default::default()
            })
            .unwrap();
        let first = picker.next_request(1, &available(), 0).unwrap().unwrap();
        assert_eq!(first.block.piece, 0);
        let canceled = picker.set_file_selection(1, false, 1).unwrap();
        assert_eq!(canceled, vec![(1, first.block)]);
        assert_eq!(
            picker
                .next_request(1, &available(), 0)
                .unwrap()
                .unwrap()
                .block
                .piece,
            1
        );
    }

    #[test]
    fn endgame_duplicates_are_delayed_bounded_and_cancelled_on_arrival() {
        let mut picker = PiecePicker::new(
            4,
            4,
            4,
            vec![FileSelection {
                id: 0,
                offset: 0,
                length: 4,
                selected: true,
                priority: 1,
            }],
            PickerConfig::default(),
            1,
        )
        .unwrap();
        let available = [0].into_iter().collect();
        let a = picker.next_request(1, &available, 0).unwrap().unwrap();
        assert!(!a.duplicate);
        assert!(
            picker
                .next_request(2, &available, 499_999_999)
                .unwrap()
                .is_none()
        );
        let b = picker
            .next_request(2, &available, 500_000_000)
            .unwrap()
            .unwrap();
        assert!(b.duplicate);
        assert!(
            picker
                .next_request(3, &available, 1_000_000_000)
                .unwrap()
                .is_none()
        );
        let result = picker.received(2, b.block).unwrap();
        assert_eq!(result.cancel_duplicate_peers, vec![1]);
        assert!(result.piece_ready_for_hash);
        assert_eq!(picker.verified_bytes(), 0);
        picker.apply_hash_result(0, false).unwrap();
        assert!(
            picker
                .next_request(3, &available, 1_000_000_000)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn integrity_counters_require_hash_success_and_respect_selected_subset() {
        let mut picker = picker();
        assert_eq!(
            picker.apply_hash_result(0, true),
            Err(ControlError::IncompletePiece)
        );
        picker.set_file_selection(1, false, 0).unwrap();
        let only_shared: BTreeSet<_> = [1].into_iter().collect();
        for _ in 0..2 {
            let request = picker.next_request(1, &only_shared, 0).unwrap().unwrap();
            picker.received(1, request.block).unwrap();
        }
        picker.apply_hash_result(1, true).unwrap();
        assert_eq!(picker.verified_bytes(), 8);
        assert_eq!(picker.selected_verified_bytes(), 6);
    }

    #[test]
    fn unexpected_blocks_and_layout_attacks_are_rejected() {
        let mut picker = picker();
        assert_eq!(
            picker.received(
                99,
                BlockKey {
                    piece: 0,
                    offset: 0,
                    length: 4
                }
            ),
            Err(ControlError::UnexpectedBlock)
        );
        assert!(PiecePicker::new(1, 1, u64::MAX, vec![], Default::default(), 100).is_err());
        assert!(
            PiecePicker::new(
                8,
                4,
                8,
                vec![FileSelection {
                    id: 1,
                    offset: 7,
                    length: 2,
                    selected: true,
                    priority: 1
                }],
                Default::default(),
                100
            )
            .is_err()
        );
        let request = picker.next_request(1, &available(), 10).unwrap().unwrap();
        assert_eq!(
            picker.expire_requests(20, 10).unwrap(),
            vec![(1, request.block)]
        );
        assert_eq!(
            picker.next_request(1, &available(), 0),
            Err(ControlError::ClockWentBackwards)
        );
    }

    #[test]
    fn selected_empty_file_never_requests_an_unselected_neighbor() {
        let files = vec![
            FileSelection {
                id: 1,
                offset: 0,
                length: 0,
                selected: true,
                priority: 255,
            },
            FileSelection {
                id: 2,
                offset: 0,
                length: 8,
                selected: false,
                priority: 1,
            },
        ];
        let mut picker = PiecePicker::new(8, 4, 8, files, Default::default(), 1).unwrap();
        assert!(
            picker
                .next_request(1, &[0].into_iter().collect(), 0)
                .unwrap()
                .is_none()
        );
    }

    fn peer(id: u128, rate: u64) -> UploadPeer {
        UploadPeer {
            id,
            interested: true,
            banned: false,
            budget_allowed: true,
            weight: 1,
            recent_download_bytes_per_second: rate,
            uploaded_bytes: 0,
        }
    }
    #[test]
    fn upload_slots_rotate_optimistic_peer_without_exceeding_ceiling() {
        let mut slots = UploadSlots::new(UploadSlotConfig {
            regular_slots: 1,
            optimistic_slot: true,
            optimistic_interval_nanoseconds: 10,
        })
        .unwrap();
        let mut peers = vec![peer(1, 100), peer(2, 10), peer(3, 5), peer(4, 1000)];
        peers[3].banned = true;
        assert_eq!(
            slots
                .select(&peers, UploadMode::Downloading, 0)
                .unwrap()
                .unchoke,
            vec![1, 2]
        );
        assert_eq!(
            slots
                .select(&peers, UploadMode::Downloading, 9)
                .unwrap()
                .unchoke,
            vec![1, 2]
        );
        assert_eq!(
            slots
                .select(&peers, UploadMode::Downloading, 10)
                .unwrap()
                .unchoke,
            vec![1, 3]
        );
        peers[0].budget_allowed = false;
        assert!(
            !slots
                .select(&peers, UploadMode::Downloading, 10)
                .unwrap()
                .unchoke
                .contains(&1)
        );
        slots
            .reconfigure(UploadSlotConfig {
                regular_slots: 0,
                optimistic_slot: false,
                optimistic_interval_nanoseconds: 0,
            })
            .unwrap();
        assert!(
            slots
                .select(&peers, UploadMode::Seeding, 10)
                .unwrap()
                .unchoke
                .is_empty()
        );
    }
    #[test]
    fn seed_slots_prioritize_least_served_weighted_peer() {
        let mut slots = UploadSlots::new(UploadSlotConfig {
            regular_slots: 1,
            optimistic_slot: false,
            optimistic_interval_nanoseconds: 0,
        })
        .unwrap();
        let mut a = peer(1, 1);
        a.uploaded_bytes = 100;
        let mut b = peer(2, 0);
        b.uploaded_bytes = 150;
        b.weight = 2;
        assert_eq!(
            slots
                .select(&[a, b], UploadMode::Seeding, 0)
                .unwrap()
                .unchoke,
            vec![2]
        );
    }
}
