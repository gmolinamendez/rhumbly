//! Re-exports the shared SCIP decoder from [`rhumbly_adapters::scip`].

pub use rhumbly_adapters::scip::*;

pub(crate) mod typed_ranges;

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::expect_used)]

    pub(crate) fn bytes_field(tag: u8, value: &[u8], output: &mut Vec<u8>) {
        output.push(tag << 3 | 2);
        write_varint(value.len() as u64, output);
        output.extend_from_slice(value);
    }

    fn int_field(tag: u8, value: u32, output: &mut Vec<u8>) {
        output.push(tag << 3);
        write_varint(u64::from(value), output);
    }

    fn write_varint(mut value: u64, output: &mut Vec<u8>) {
        while value >= 128 {
            output.push(u8::try_from(value & 127).expect("low seven bits") | 128);
            value >>= 7;
        }
        output.push(u8::try_from(value).expect("low seven bits"));
    }

    pub(crate) fn occurrence(range: &[u32], symbol: &str, roles: u32, packed: bool) -> Vec<u8> {
        let mut output = Vec::new();
        if packed {
            let mut values = Vec::new();
            for value in range {
                write_varint(u64::from(*value), &mut values);
            }
            bytes_field(1, &values, &mut output);
        } else {
            for value in range {
                int_field(1, *value, &mut output);
            }
        }
        bytes_field(2, symbol.as_bytes(), &mut output);
        int_field(3, roles, &mut output);
        output
    }

    pub(crate) fn document(path: &str, encoding: u32, occurrences: &[Vec<u8>]) -> Vec<u8> {
        let mut document = Vec::new();
        bytes_field(1, path.as_bytes(), &mut document);
        for occurrence in occurrences {
            bytes_field(2, occurrence, &mut document);
        }
        bytes_field(4, b"rust", &mut document);
        int_field(6, encoding, &mut document);
        document
    }
}
