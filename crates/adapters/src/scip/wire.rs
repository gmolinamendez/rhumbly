use super::ScipError;

const MAX_STRING: usize = 64 * 1024;

pub(super) struct Wire<'a>(&'a [u8]);

pub(super) enum Field<'a> {
    Integer(u64),
    Bytes(&'a [u8]),
    Fixed,
}

impl<'a> Wire<'a> {
    pub(super) fn new(input: &'a [u8]) -> Self {
        Self(input)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn varint(&mut self) -> Result<u64, ScipError> {
        let mut value = 0;
        for shift in (0..=63).step_by(7) {
            let [byte, ..] = self.take(1)? else {
                return Err(ScipError::Malformed("truncated varint"));
            };
            if shift == 63 && *byte > 1 {
                return Err(ScipError::Malformed("varint overflow"));
            }
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(ScipError::Malformed("overlong varint"))
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], ScipError> {
        let (head, tail) = self
            .0
            .split_at_checked(length)
            .ok_or(ScipError::Malformed("truncated field"))?;
        self.0 = tail;
        Ok(head)
    }

    pub(super) fn field(&mut self) -> Result<Option<(u64, Field<'a>)>, ScipError> {
        if self.is_empty() {
            return Ok(None);
        }
        let key = self.varint()?;
        let number = key >> 3;
        if number == 0 || number >= 1 << 29 {
            return Err(ScipError::Malformed("invalid field number"));
        }
        let field = match key & 7 {
            0 => Field::Integer(self.varint()?),
            2 => {
                let length = usize::try_from(self.varint()?)
                    .map_err(|_| ScipError::Malformed("invalid field length"))?;
                Field::Bytes(self.take(length)?)
            }
            1 | 5 => {
                self.take(if key & 7 == 1 { 8 } else { 4 })?;
                Field::Fixed
            }
            _ => return Err(ScipError::Malformed("unsupported wire type")),
        };
        Ok(Some((number, field)))
    }
}

impl<'a> Field<'a> {
    pub(super) fn bytes(self) -> Result<&'a [u8], ScipError> {
        match self {
            Self::Bytes(bytes) => Ok(bytes),
            _ => Err(ScipError::Malformed("expected length-delimited field")),
        }
    }

    pub(super) fn integer(self) -> Result<u64, ScipError> {
        match self {
            Self::Integer(value) => Ok(value),
            _ => Err(ScipError::Malformed("expected integer field")),
        }
    }

    pub(super) fn string(self) -> Result<&'a str, ScipError> {
        let bytes = self.bytes()?;
        if bytes.len() > MAX_STRING {
            return Err(ScipError::Limit("string"));
        }
        Ok(std::str::from_utf8(bytes)?)
    }
}
