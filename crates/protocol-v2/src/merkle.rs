//! BEP 52 file Merkle trees. Missing leaves are all-zero digests, not hashes of zero bytes.
use crate::{Error, hash::sha256};
pub const BLOCK_LENGTH: usize = 16 * 1024;

pub fn parent(left: [u8; 32], right: [u8; 32]) -> [u8; 32] {
    let mut pair = [0u8; 64];
    pair[..32].copy_from_slice(&left);
    pair[32..].copy_from_slice(&right);
    sha256(&pair)
}
pub fn zero_hash(level: u32) -> Result<[u8; 32], Error> {
    if level > 63 {
        return Err(Error::Limit("Merkle height"));
    }
    let mut x = [0; 32];
    for _ in 0..level {
        x = parent(x, x);
    }
    Ok(x)
}

pub fn root_from_hashes(hashes: &[[u8; 32]], padding: [u8; 32]) -> Result<[u8; 32], Error> {
    if hashes.is_empty() {
        return Err(Error::Invalid("empty Merkle layer"));
    }
    let size = hashes
        .len()
        .checked_next_power_of_two()
        .ok_or(Error::Limit("Merkle layer size"))?;
    let mut layer = Vec::with_capacity(size);
    layer.extend_from_slice(hashes);
    layer.resize(size, padding);
    while layer.len() > 1 {
        for i in 0..layer.len() / 2 {
            layer[i] = parent(layer[2 * i], layer[2 * i + 1]);
        }
        layer.truncate(layer.len() / 2);
    }
    Ok(layer[0])
}

pub fn file_root(data: &[u8]) -> Result<Option<[u8; 32]>, Error> {
    if data.is_empty() {
        return Ok(None);
    }
    let leaves: Vec<_> = data.chunks(BLOCK_LENGTH).map(sha256).collect();
    root_from_hashes(&leaves, [0; 32]).map(Some)
}

pub fn piece_layer(data: &[u8], piece_length: u64) -> Result<Vec<[u8; 32]>, Error> {
    let piece = valid_piece_length(piece_length)?;
    if data.len() <= piece {
        return Ok(Vec::new());
    }
    let leaf_count = piece / BLOCK_LENGTH;
    let mut result = Vec::with_capacity(data.len().div_ceil(piece));
    for chunk in data.chunks(piece) {
        let mut leaves: Vec<_> = chunk.chunks(BLOCK_LENGTH).map(sha256).collect();
        leaves.resize(leaf_count, [0; 32]);
        result.push(root_from_hashes(&leaves, [0; 32])?);
    }
    Ok(result)
}

pub fn verify_piece_layer(
    file_length: u64,
    piece_length: u64,
    hashes: &[[u8; 32]],
    root: [u8; 32],
) -> Result<(), Error> {
    valid_piece_length(piece_length)?;
    if file_length <= piece_length {
        return Err(Error::Invalid("piece layer for short or empty file"));
    }
    let count = file_length.div_ceil(piece_length);
    if hashes.len() as u64 != count {
        return Err(Error::Integrity("piece layer count"));
    }
    let level = piece_length.ilog2() - 14;
    if root_from_hashes(hashes, zero_hash(level)?)? != root {
        return Err(Error::Integrity("piece layer root"));
    }
    Ok(())
}

pub fn verify_file_piece(
    data: &[u8],
    file_length: u64,
    piece_length: u64,
    piece_index: u64,
    expected: [u8; 32],
) -> Result<(), Error> {
    let piece = valid_piece_length(piece_length)?;
    let count = file_length.div_ceil(piece_length);
    if piece_index >= count {
        return Err(Error::Invalid("file piece index"));
    }
    let remaining = file_length
        .checked_sub(
            piece_index
                .checked_mul(piece_length)
                .ok_or(Error::Limit("piece offset"))?,
        )
        .ok_or(Error::Invalid("piece offset"))?;
    if data.len() as u64 != remaining.min(piece_length) {
        return Err(Error::Integrity("piece byte length"));
    }
    let mut leaves: Vec<_> = data.chunks(BLOCK_LENGTH).map(sha256).collect();
    if file_length > piece_length {
        leaves.resize(piece / BLOCK_LENGTH, [0; 32]);
    }
    if root_from_hashes(&leaves, [0; 32])? != expected {
        return Err(Error::Integrity("file piece hash"));
    }
    Ok(())
}

pub fn verify_proof(
    leaf: [u8; 32],
    mut index: u64,
    siblings: &[[u8; 32]],
    root: [u8; 32],
) -> Result<(), Error> {
    if siblings.len() > 63 {
        return Err(Error::Limit("Merkle proof height"));
    }
    if index >> siblings.len() != 0 {
        return Err(Error::Invalid("Merkle proof index"));
    }
    let mut hash = leaf;
    for sibling in siblings {
        hash = if index & 1 == 0 {
            parent(hash, *sibling)
        } else {
            parent(*sibling, hash)
        };
        index >>= 1;
    }
    if hash != root {
        return Err(Error::Integrity("Merkle proof"));
    }
    Ok(())
}

pub fn valid_piece_length(n: u64) -> Result<usize, Error> {
    if n < 16 * 1024 || !n.is_power_of_two() {
        return Err(Error::Invalid("v2 piece length"));
    }
    usize::try_from(n).map_err(|_| Error::Limit("piece size for target"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zero_padding_is_digest_not_data() {
        let a = sha256(&vec![1; BLOCK_LENGTH]);
        let b = sha256(&vec![2; BLOCK_LENGTH]);
        let c = sha256(&[3]);
        let mut data = vec![1; BLOCK_LENGTH];
        data.extend(vec![2; BLOCK_LENGTH]);
        data.push(3);
        assert_eq!(
            file_root(&data).unwrap(),
            Some(parent(parent(a, b), parent(c, [0; 32])))
        );
    }
    #[test]
    fn layers_and_piece_verify() {
        let data = vec![7u8; BLOCK_LENGTH * 5 + 12];
        let root = file_root(&data).unwrap().unwrap();
        let hashes = piece_layer(&data, (BLOCK_LENGTH * 2) as u64).unwrap();
        assert_eq!(hashes.len(), 3);
        verify_piece_layer(data.len() as u64, (BLOCK_LENGTH * 2) as u64, &hashes, root).unwrap();
        verify_file_piece(
            &data[BLOCK_LENGTH * 4..],
            data.len() as u64,
            (BLOCK_LENGTH * 2) as u64,
            2,
            hashes[2],
        )
        .unwrap();
        let mut wrong = hashes;
        wrong[2][4] ^= 1;
        assert!(
            verify_piece_layer(data.len() as u64, (BLOCK_LENGTH * 2) as u64, &wrong, root).is_err()
        );
    }
    #[test]
    fn proof_index_and_order() {
        let a = sha256(b"a");
        let b = sha256(b"b");
        let root = parent(a, b);
        verify_proof(a, 0, &[b], root).unwrap();
        assert!(verify_proof(a, 1, &[b], root).is_err());
        assert!(verify_proof(a, 2, &[b], root).is_err());
    }
}
