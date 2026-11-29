//! The integer encodings of replay bytes, shared by the replay container (`ibc-replay`) and the games that
//! encode their recorded inputs (`RecordedInput::data`): LEB128 varints, zigzag for signed values, and
//! fixed little-endian u64s.

pub fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

pub fn put_zigzag(out: &mut Vec<u8>, v: i32) {
    put_varint(out, ((v << 1) ^ (v >> 31)) as u32 as u64);
}

/// Reads what the `put_` functions wrote. Errors say what was wrong, not where: the caller adds that.
pub struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes, pos: 0 }
    }

    /// True once every byte was read.
    pub fn is_done(&self) -> bool {
        self.pos == self.bytes.len()
    }

    pub fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    pub fn varint(&mut self) -> Result<u64, String> {
        let mut v = 0u64;
        let mut shift = 0;
        loop {
            let b = self.byte()?;
            if shift >= 64 {
                return Err("varint too long".into());
            }
            v |= ((b & 0x7f) as u64) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
            shift += 7;
        }
    }

    pub fn u32(&mut self) -> Result<u32, String> {
        u32::try_from(self.varint()?).map_err(|_| "value out of range".to_string())
    }

    pub fn zigzag(&mut self) -> Result<i32, String> {
        let v = self.u32()?;
        Ok(((v >> 1) as i32) ^ -((v & 1) as i32))
    }

    /// A fixed 8-byte little-endian value.
    pub fn u64_le(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().expect("took 8 bytes")))
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.bytes.len()).ok_or("truncated")?;
        let s = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    /// A varint length, then that many bytes.
    pub fn bytes(&mut self) -> Result<&'a [u8], String> {
        let len = usize::try_from(self.varint()?).map_err(|_| "length out of range".to_string())?;
        self.take(len)
    }

    /// Everything not read yet.
    pub fn rest(&mut self) -> &'a [u8] {
        let s = &self.bytes[self.pos..];
        self.pos = self.bytes.len();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_round_trip_and_damage_is_reported() {
        let mut out = Vec::new();
        put_varint(&mut out, u64::MAX);
        put_varint(&mut out, u32::MAX as u64);
        for v in [i32::MIN, -1, 0, 1, i32::MAX] {
            put_zigzag(&mut out, v);
        }
        out.extend_from_slice(&7u64.to_le_bytes());
        put_varint(&mut out, 2);
        out.extend_from_slice(b"hi!");
        let mut r = Reader::new(&out);
        assert_eq!((r.varint(), r.u32()), (Ok(u64::MAX), Ok(u32::MAX)));
        for v in [i32::MIN, -1, 0, 1, i32::MAX] {
            assert_eq!(r.zigzag(), Ok(v));
        }
        assert_eq!((r.u64_le(), r.bytes()), (Ok(7), Ok(&b"hi"[..])));
        assert_eq!(r.rest(), b"!");
        assert!(r.is_done());
        assert_eq!(r.byte().unwrap_err(), "truncated");

        assert_eq!(Reader::new(&[0xff; 11]).varint().unwrap_err(), "varint too long");
        let mut big = Vec::new();
        put_varint(&mut big, 1 << 32);
        assert_eq!(Reader::new(&big).u32().unwrap_err(), "value out of range");
        assert_eq!(Reader::new(&[5, 1]).bytes().unwrap_err(), "truncated");
    }
}
