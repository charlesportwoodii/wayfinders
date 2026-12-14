pub(super) enum Committed {
    Saved,
    Conflict(u64),
}
