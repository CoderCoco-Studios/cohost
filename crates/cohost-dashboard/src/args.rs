//! The dashboard's start options (DASH-SRV-CTRL-012).

pub const DASHBOARD_USAGE: &str = "usage: mise run dashboard [--host <address>] [--advanced] [--open]";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DashboardFlags {
    pub host: Option<String>,
    pub advanced: bool,
    pub open: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgsRefused {
    pub why: String,
}

impl ArgsRefused {
    pub fn usage(&self) -> &'static str {
        DASHBOARD_USAGE
    }

    /// The two lines the binary writes to standard error.
    pub fn stderr_text(&self) -> String {
        todo!()
    }
}

pub fn valid_host(_v: &str) -> bool {
    todo!()
}

pub fn parse_dashboard_args(_args: &[String]) -> Result<DashboardFlags, ArgsRefused> {
    todo!()
}
