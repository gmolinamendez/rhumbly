use super::{
    ScipError,
    wire::{Field, Wire},
};

/// One SCIP range, preferring the typed Protobuf oneof over legacy coordinates.
#[derive(Default)]
pub(super) struct OccurrenceRange {
    legacy: Coordinates,
    typed: Option<TypedRange>,
}

struct TypedRange {
    width: usize,
    values: [Option<u32>; 4],
}

impl OccurrenceRange {
    pub(super) fn extend_legacy(&mut self, field: Field<'_>) -> Result<(), ScipError> {
        self.legacy.extend(field)
    }

    pub(super) fn read_typed(&mut self, bytes: &[u8], width: usize) -> Result<(), ScipError> {
        let range = self.typed.get_or_insert_with(|| TypedRange::new(width));
        // A repeated message for the same oneof arm merges with its previous coordinates.
        if range.width != width {
            *range = TypedRange::new(width);
        }
        let mut wire = Wire::new(bytes);
        while let Some((tag, field)) = wire.field()? {
            if (1..=width as u64).contains(&tag) {
                let index = tag as usize - 1;
                range.values[index] = i32::try_from(field.integer()?)
                    .ok()
                    .map(|value| value as u32);
            }
        }
        Ok(())
    }

    pub(super) fn finish(self) -> Option<Vec<u32>> {
        match self.typed {
            Some(range) => range.values[..range.width].iter().copied().collect(),
            None => self.legacy.finish(),
        }
    }
}

impl TypedRange {
    fn new(width: usize) -> Self {
        Self {
            width,
            // Absent protobuf coordinates default to 0. Empty ranges are dropped
            // when converting to byte ranges in scip_ingest.rs.
            values: [Some(0); 4],
        }
    }
}

#[derive(Default)]
struct Coordinates {
    values: [u32; 4],
    count: usize,
    invalid: bool,
}

impl Coordinates {
    fn push(&mut self, value: u64) {
        match (self.values.get_mut(self.count), i32::try_from(value)) {
            (Some(slot), Ok(value)) => {
                *slot = value as u32;
                self.count += 1;
            }
            _ => self.invalid = true,
        }
    }

    fn extend(&mut self, field: Field<'_>) -> Result<(), ScipError> {
        if let Field::Integer(value) = field {
            self.push(value);
        } else {
            let mut packed = Wire::new(field.bytes()?);
            while !packed.is_empty() {
                self.push(packed.varint()?);
            }
        }
        Ok(())
    }

    fn finish(self) -> Option<Vec<u32>> {
        (!self.invalid && matches!(self.count, 3 | 4)).then(|| self.values[..self.count].to_vec())
    }
}
