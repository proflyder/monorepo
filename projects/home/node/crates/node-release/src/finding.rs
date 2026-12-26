use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Outcome {
    Pass,
    Fail,
    Manual,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub outcome: Outcome,
    pub check: String,
    pub detail: String,
}

impl Finding {
    pub fn new(passed: bool, check: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            outcome: if passed { Outcome::Pass } else { Outcome::Fail },
            check: check.into(),
            detail: detail.into(),
        }
    }

    pub fn manual(check: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            outcome: Outcome::Manual,
            check: check.into(),
            detail: detail.into(),
        }
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let outcome = format!("{:?}", self.outcome).to_uppercase();
        write!(formatter, "{outcome:<6} {} ({})", self.check, self.detail)
    }
}

#[must_use]
pub fn failed(findings: &[Finding]) -> bool {
    findings.is_empty()
        || findings
            .iter()
            .any(|finding| finding.outcome == Outcome::Fail)
}
