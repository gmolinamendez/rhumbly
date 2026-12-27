//! Supplements the shared decoder with the typed occurrence ranges emitted by scip-go.
use super::{Index, ScipError};

pub(crate) fn apply(mut bytes: &[u8], index: &mut Index<'_>) -> Result<(), ScipError> {
    let mut documents = index.documents.iter_mut();
    while let Some((tag, field)) = field(&mut bytes)? {
        if tag != 2 {
            continue;
        }
        let mut document = field.bytes()?;
        let decoded = documents
            .next()
            .ok_or(ScipError::Malformed("document count mismatch"))?;
        let mut occurrences = decoded.occurrences.iter_mut();
        while let Some((tag, field)) = self::field(&mut document)? {
            if tag == 2 {
                let occurrence = occurrences
                    .next()
                    .ok_or(ScipError::Malformed("occurrence count mismatch"))?;
                apply_occurrence(field.bytes()?, &mut occurrence.range)?;
            }
        }
    }
    Ok(())
}

fn apply_occurrence(mut bytes: &[u8], range: &mut Option<Vec<u32>>) -> Result<(), ScipError> {
    while let Some((tag, field)) = field(&mut bytes)? {
        let length = match tag {
            8 => 3, // SingleLineRange
            9 => 4, // MultiLineRange
            _ => continue,
        };
        *range = coordinates(field.bytes()?, length)?;
    }
    Ok(())
}

fn coordinates(mut bytes: &[u8], length: usize) -> Result<Option<Vec<u32>>, ScipError> {
    // Protobuf omits zero-valued line and column fields.
    let mut coordinates = [0; 4];
    while let Some((tag, field)) = field(&mut bytes)? {
        if let Ok(tag) = usize::try_from(tag)
            && (1..=length).contains(&tag)
        {
            let Field::Integer(value) = field else {
                return Err(ScipError::Malformed("expected typed range coordinate"));
            };
            let Ok(value) = i32::try_from(value) else {
                return Ok(None);
            };
            coordinates[tag - 1] = value as u32;
        }
    }
    Ok(Some(coordinates[..length].to_vec()))
}

enum Field<'a> {
    Integer(u64),
    Bytes(&'a [u8]),
    Fixed,
}

impl<'a> Field<'a> {
    fn bytes(self) -> Result<&'a [u8], ScipError> {
        match self {
            Self::Bytes(bytes) => Ok(bytes),
            _ => Err(ScipError::Malformed(
                "expected length-delimited typed range message",
            )),
        }
    }
}

fn field<'a>(bytes: &mut &'a [u8]) -> Result<Option<(u64, Field<'a>)>, ScipError> {
    if bytes.is_empty() {
        return Ok(None);
    }
    let key = varint(bytes)?;
    let tag = key >> 3;
    if !(1..=(1 << 29) - 1).contains(&tag) {
        return Err(ScipError::Malformed("invalid typed range field number"));
    }
    let value = match key & 7 {
        0 => Field::Integer(varint(bytes)?),
        1 => {
            take(bytes, 8)?;
            Field::Fixed
        }
        2 => {
            let length = usize::try_from(varint(bytes)?)
                .map_err(|_| ScipError::Malformed("invalid message length"))?;
            Field::Bytes(take(bytes, length)?)
        }
        5 => {
            take(bytes, 4)?;
            Field::Fixed
        }
        _ => return Err(ScipError::Malformed("unsupported wire type")),
    };
    Ok(Some((tag, value)))
}

fn take<'a>(bytes: &mut &'a [u8], length: usize) -> Result<&'a [u8], ScipError> {
    let (prefix, rest) = bytes
        .split_at_checked(length)
        .ok_or(ScipError::Malformed("truncated typed range message"))?;
    *bytes = rest;
    Ok(prefix)
}

fn varint(bytes: &mut &[u8]) -> Result<u64, ScipError> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let byte = take(bytes, 1)?[0];
        if shift == 63 && byte > 1 {
            break;
        }
        value |= u64::from(byte & 127) << shift;
        if byte < 128 {
            return Ok(value);
        }
    }
    Err(ScipError::Malformed("typed range varint overflow"))
}

#[cfg(test)]
mod tests {
    use super::{apply_occurrence, coordinates};
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn arbitrary_typed_range_payloads_stay_bounded(
            bytes in proptest::collection::vec(any::<u8>(), 0..256),
            length in 3..=4usize
        ) {
            if let Ok(Some(range)) = coordinates(&bytes, length) {
                prop_assert_eq!(range.len(), length);
                prop_assert!(range.iter().all(|coordinate| i32::try_from(*coordinate).is_ok()));
            }
        }
    }

    #[test]
    fn typed_ranges_take_precedence_and_omitted_coordinates_default_to_zero() {
        let mut range = Some(vec![1, 2, 3]);
        assert!(apply_occurrence(&[74, 4, 24, 1, 32, 5], &mut range).is_ok());
        assert_eq!(range, Some(vec![0, 0, 1, 5]));
    }

    #[test]
    fn malformed_and_out_of_bounds_coordinates_are_rejected() {
        let mut range = Some(vec![1, 2, 3]);
        assert!(apply_occurrence(&[66, 3, 24, 128], &mut range).is_err());
        assert!(apply_occurrence(&[66, 6, 24, 128, 128, 128, 128, 8], &mut range).is_ok());
        assert_eq!(range, None);
    }
}
