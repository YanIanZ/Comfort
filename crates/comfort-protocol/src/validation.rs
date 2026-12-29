//! Allocation-free checks for application-defined payloads.
use comfort_core::{ComfortError, ComfortResult};

/// Validates UTF-8 and its byte budget before any owned copy.
pub fn text(bytes: &[u8], limit: usize) -> ComfortResult<&str> {
    if bytes.len() > limit {
        return Err(ComfortError::limit_exceeded("text byte limit"));
    }
    std::str::from_utf8(bytes).map_err(|_| ComfortError::validation("invalid UTF-8"))
}

/// Reads exactly N finite, network-order coordinates without heap allocation.
///
/// ```
/// assert_eq!(comfort_protocol::validation::coordinates::<2>(&[0;8]).unwrap(),[0.;2]);
/// ```
pub fn coordinates<const N: usize>(bytes: &[u8]) -> ComfortResult<[f32; N]> {
    if N == 0 || N > 4 || bytes.len() != N * 4 {
        return Err(ComfortError::validation("invalid coordinate length"));
    }
    let mut result = [0.; N];
    for (out, b) in result.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *out = f32::from_be_bytes(*b);
        if !out.is_finite() {
            return Err(ComfortError::validation("nonfinite coordinate"));
        }
    }
    Ok(result)
}

/// Cumulative element and byte quotas for one decoded message.
#[derive(Debug)]
pub struct DecodeBudget {
    items: usize,
    bytes: usize,
    depth: usize,
}

impl DecodeBudget {
    /// Sets aggregate item, allocation and nesting ceilings.
    pub fn new(items: usize, bytes: usize, depth: usize) -> Self {
        Self {
            items,
            bytes,
            depth,
        }
    }

    /// Charges a collection before allocating it. Use the decoder's actual
    /// nesting level and charge any separately allocated strings or children.
    ///
    /// ```
    /// let mut budget = comfort_protocol::validation::DecodeBudget::new(8,32,2);
    /// assert_eq!(budget.charge::<u32>(8,1).unwrap(),32);
    /// assert!(budget.charge::<u8>(1,2).is_err());
    /// ```
    pub fn charge<T>(&mut self, count: usize, depth: usize) -> ComfortResult<usize> {
        let bytes = count
            .checked_mul(std::mem::size_of::<T>())
            .ok_or_else(|| ComfortError::limit_exceeded("allocation overflow"))?;
        if count > self.items || bytes > self.bytes || depth > self.depth {
            return Err(ComfortError::limit_exceeded("decode budget exceeded"));
        }
        self.items -= count;
        self.bytes -= bytes;
        Ok(bytes)
    }
}

#[test]
fn rejects_invalid_data_without_wrapping() {
    let mut budget = DecodeBudget::new(2, 8, 1);
    assert!(budget.charge::<u64>(usize::MAX, 1).is_err());
    assert!(budget.charge::<u64>(1, 2).is_err());
    assert_eq!(budget.charge::<u64>(1, 1).unwrap(), 8);
    assert!(budget.charge::<u8>(1, 1).is_err());
    assert!(text(&[255], 1).is_err());
    assert!(text(b"abc", 2).is_err());
    assert!(coordinates::<1>(&f32::NAN.to_be_bytes()).is_err());
    assert!(coordinates::<3>(&[0; 8]).is_err());
}
