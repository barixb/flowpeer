//! CRC-64/ECMA-182 detects accidental corruption; it is not an authentication mechanism.
pub(crate) fn crc64(bytes: &[u8]) -> u64 {
    let mut crc = 0u64;
    for &byte in bytes {
        crc = (crc << 8) ^ TABLE[((crc >> 56) as u8 ^ byte) as usize];
    }
    crc
}
const TABLE: [u64; 256] = table();
const fn table() -> [u64; 256] {
    let mut result = [0; 256];
    let mut index = 0;
    while index < 256 {
        let mut crc = (index as u64) << 56;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & (1 << 63) != 0 {
                (crc << 1) ^ 0x42f0_e1eb_a9ea_3693
            } else {
                crc << 1
            };
            bit += 1;
        }
        result[index] = crc;
        index += 1;
    }
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn ecma_reference_vector() {
        assert_eq!(super::crc64(b"123456789"), 0x6c40_df5f_0b49_7347);
    }
}
