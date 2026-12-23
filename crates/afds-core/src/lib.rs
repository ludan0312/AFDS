#![forbid(unsafe_code)]

pub const NAME: &str = "Autopilot Flight Director System";
pub const DEFAULT_PORT: u16 = 49157;

/// No network activity. Accept only an explicit nonzero TCP port or the default.
pub fn port(value: Option<i64>) -> Option<u16> {
    u16::try_from(value.unwrap_or(i64::from(DEFAULT_PORT)))
        .ok()
        .filter(|v| *v != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_and_bounds() {
        assert_eq!(port(None), Some(49157));
        for p in [1, 49158, 65535] {
            assert_eq!(port(Some(p)), Some(p as u16));
        }
    }
    #[test]
    fn reject_without_truncation() {
        for p in [i64::MIN, -1, 0, 65536, i64::MAX] {
            assert_eq!(port(Some(p)), None);
        }
    }
}
