#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProblemKind {
    ParseFailed,
    DeleteWithoutTombstone,
    EmptyWithoutFlag,
    BulkWithoutFlag,
    MissingFromConsul,
}
