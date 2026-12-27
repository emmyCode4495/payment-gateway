use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Strongly typed money amount. Always positive for transaction amounts.
/// Uses rust_decimal for precise financial calculations (no floating point).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Money(Decimal);

impl Money {
    pub fn new(amount: Decimal) -> Result<Self, String> {
        if amount.is_sign_negative() {
            return Err("Amount cannot be negative".into());
        }
        if amount.scale() > 4 {
            return Err("Too many decimal places (max 4)".into());
        }
        Ok(Self(amount))
    }

    pub fn zero() -> Self {
        Self(Decimal::ZERO)
    }

    pub fn from_str_exact(s: &str) -> Result<Self, String> {
        let d = Decimal::from_str(s).map_err(|e| e.to_string())?;
        Self::new(d)
    }

    pub fn as_decimal(&self) -> Decimal {
        self.0
    }

    pub fn is_zero(&self) -> bool {
        self.0.is_zero()
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<Decimal> for Money {
    fn from(d: Decimal) -> Self {
        // Caller must validate; used internally after checks
        Self(d)
    }
}
