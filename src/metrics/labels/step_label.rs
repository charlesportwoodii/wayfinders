use crate::dns::Step;

/// Where a query was answered. `Error` is a FORMERR or NOTIMP before resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepLabel {
    Override,
    Zone,
    Forward,
    Default,
    Error,
}

impl StepLabel {
    /// The label name this value goes under.
    pub const LABEL: &'static str = "step";
    pub const COUNT: usize = 5;
    pub const ALL: [StepLabel; 5] = [
        StepLabel::Override,
        StepLabel::Zone,
        StepLabel::Forward,
        StepLabel::Default,
        StepLabel::Error,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn as_str(self) -> &'static str {
        match self {
            StepLabel::Override => "override",
            StepLabel::Zone => "zone",
            StepLabel::Forward => "forward",
            StepLabel::Default => "default",
            StepLabel::Error => "error",
        }
    }

    pub fn of(step: &Step) -> StepLabel {
        match step {
            Step::Override => StepLabel::Override,
            Step::Zone => StepLabel::Zone,
            Step::Forward(_) => StepLabel::Forward,
            Step::Default => StepLabel::Default,
        }
    }
}
