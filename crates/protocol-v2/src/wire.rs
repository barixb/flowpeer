//! Structural codec for BEP52 hash messages (not a peer connection state machine).
use crate::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HashRequest {
    pub pieces_root: [u8; 32],
    pub base_layer: u32,
    pub index: u32,
    pub length: u32,
    pub proof_layers: u32,
}
impl HashRequest {
    pub fn validate(&self) -> Result<(), Error> {
        if self.base_layer > 63 || self.proof_layers > 63 {
            return Err(Error::Limit("hash message tree depth"));
        }
        if self.length < 2
            || self.length > 512
            || !self.length.is_power_of_two()
            || self.index % self.length != 0
        {
            return Err(Error::Invalid("hash request range"));
        }
        self.index
            .checked_add(self.length)
            .ok_or(Error::Limit("hash request range"))?;
        Ok(())
    }
    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.pieces_root);
        for n in [self.base_layer, self.index, self.length, self.proof_layers] {
            out.extend_from_slice(&n.to_be_bytes());
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HashMessage {
    Request(HashRequest),
    Hashes {
        request: HashRequest,
        hashes: Vec<[u8; 32]>,
    },
    Reject(HashRequest),
}

impl HashMessage {
    /// Input includes message ID, excludes the four-byte wire length prefix.
    /// Proof contents and outstanding-request correlation must be checked by the engine.
    pub fn decode(payload: &[u8]) -> Result<Self, Error> {
        if payload.len() < 49 {
            return Err(Error::Invalid("truncated hash message"));
        }
        let pieces_root = payload[1..33].try_into().unwrap();
        let mut values = [0; 4];
        for (n, c) in values.iter_mut().zip(payload[33..49].chunks_exact(4)) {
            *n = u32::from_be_bytes(c.try_into().unwrap());
        }
        let request = HashRequest {
            pieces_root,
            base_layer: values[0],
            index: values[1],
            length: values[2],
            proof_layers: values[3],
        };
        request.validate()?;
        match payload[0] {
            21 | 23 => {
                if payload.len() != 49 {
                    return Err(Error::Invalid("hash request/reject trailing bytes"));
                }
                Ok(if payload[0] == 21 {
                    Self::Request(request)
                } else {
                    Self::Reject(request)
                })
            }
            22 => {
                let bytes = &payload[49..];
                if bytes.len() % 32 != 0 {
                    return Err(Error::Invalid("hash response digest size"));
                }
                let count = bytes.len() / 32;
                if count < request.length as usize
                    || count > (request.length + request.proof_layers) as usize
                {
                    return Err(Error::Invalid("hash response count"));
                }
                Ok(Self::Hashes {
                    request,
                    hashes: bytes
                        .chunks_exact(32)
                        .map(|h| h.try_into().unwrap())
                        .collect(),
                })
            }
            _ => Err(Error::Invalid("hash message ID")),
        }
    }
    /// Produces a length-prefixed message. This does not send anything to a socket.
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        let (id, r, hashes) = match self {
            Self::Request(r) => (21, r, None),
            Self::Reject(r) => (23, r, None),
            Self::Hashes { request, hashes } => (22, request, Some(hashes)),
        };
        r.validate()?;
        let mut body = vec![id];
        r.write(&mut body);
        if let Some(hashes) = hashes {
            for h in hashes {
                body.extend_from_slice(h);
            }
        }
        Self::decode(&body)?;
        let mut out = (body.len() as u32).to_be_bytes().to_vec();
        out.extend(body);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codec_and_hostile_bounds() {
        let request = HashRequest {
            pieces_root: [19; 32],
            base_layer: 0,
            index: 4,
            length: 4,
            proof_layers: 2,
        };
        for message in [
            HashMessage::Request(request),
            HashMessage::Reject(request),
            HashMessage::Hashes {
                request,
                hashes: vec![[7; 32]; 6],
            },
        ] {
            let encoded = message.encode().unwrap();
            assert_eq!(HashMessage::decode(&encoded[4..]).unwrap(), message);
            assert_eq!(
                u32::from_be_bytes(encoded[..4].try_into().unwrap()) as usize,
                encoded.len() - 4
            );
        }
        let mut invalid = request;
        invalid.index = 3;
        assert!(invalid.validate().is_err());
        invalid = request;
        invalid.length = 1024;
        assert!(invalid.validate().is_err());
        assert!(HashMessage::decode(&[21; 48]).is_err());
        assert!(
            HashMessage::Hashes {
                request,
                hashes: vec![[0; 32]; 7]
            }
            .encode()
            .is_err()
        );
    }
}
