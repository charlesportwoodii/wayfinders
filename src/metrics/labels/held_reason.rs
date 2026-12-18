use crate::store::ProblemKind;

/// Why a change from Consul was held back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldReason {
    Parse,
    Tombstone,
    Bulk,
    Wipe,
}

impl HeldReason {
    /// The label name this value goes under.
    pub const LABEL: &'static str = "reason";
    pub const COUNT: usize = 4;
    pub const ALL: [HeldReason; 4] = [
        HeldReason::Parse,
        HeldReason::Tombstone,
        HeldReason::Bulk,
        HeldReason::Wipe,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn as_str(self) -> &'static str {
        match self {
            HeldReason::Parse => "parse",
            HeldReason::Tombstone => "tombstone",
            HeldReason::Bulk => "bulk",
            HeldReason::Wipe => "wipe",
        }
    }

    pub fn of(kind: ProblemKind) -> HeldReason {
        match kind {
            ProblemKind::ParseFailed => HeldReason::Parse,
            ProblemKind::DeleteWithoutTombstone | ProblemKind::MissingFromConsul => {
                HeldReason::Tombstone
            }
            ProblemKind::EmptyWithoutFlag => HeldReason::Wipe,
            ProblemKind::BulkWithoutFlag => HeldReason::Bulk,
        }
    }
}
